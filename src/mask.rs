//! The mask over sensitive data in a picture (BACKLOG M-96; operator, 2026-12-18): the text Windows
//! reads in it is compared with fixed shapes, on this machine and with no model, and every word
//! of a datum is painted over before the picture is made smaller, answered, saved or sent. Solid, not a
//! blur: nothing of what was there stays in the pixels.
//!
//! Known shapes only: an e-mail address, a card, a CPF, a CNPJ, a telephone, a key or token, and what
//! follows the name of a credential. A name or an address in free text has none and stays visible.

use std::ops::Range;

use win32::capture::Bgra;
use win32::ocr::Word;

/// The words that name a credential, in the languages Motus's people write.
pub(crate) const SECRET_WORDS: [&str; 10] = [
    "password",
    "passwd",
    "pwd",
    "contraseña",
    "senha",
    "token",
    "secret",
    "api key",
    "apikey",
    "api_key",
];

/// Whether the person turned the mask on, read for each picture. Settings that cannot be read leave it on.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub(crate) fn on() -> bool {
    crate::engine::load().map_or(true, |(_, config)| config.privacy.mask)
}

/// Covers the sensitive data in `shot`, and answers how many data were covered. `Err` when the text
/// could not be read, or not all of it: such a picture is never given.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub(crate) fn cover(shot: &mut Bgra) -> Result<usize, String> {
    let (lines, more) = win32::ocr::read(shot)
        .map_err(|e| format!("the text of the picture was not read ({e:?})"))?;
    if more {
        return Err("the picture has more lines of text than are read at once".to_owned());
    }
    let mut covered = 0;
    for line in &lines {
        let (places, data) = places(&line.words);
        covered += data;
        for place in places {
            paint(shot, place);
        }
    }
    Ok(covered)
}

/// The places to cover in one line of text, and how many data they are.
fn places(words: &[Word]) -> (Vec<[i32; 4]>, usize) {
    let mut text = Vec::new();
    let mut spans = Vec::with_capacity(words.len());
    for word in words {
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.len();
        text.extend(word.text.chars());
        spans.push(start..text.len());
    }
    let data = sensitive(&text);
    let places = words
        .iter()
        .zip(&spans)
        .filter(|(_, span)| {
            data.iter()
                .any(|datum| datum.start < span.end && span.start < datum.end)
        })
        .map(|(word, _)| word.place)
        .collect();
    (places, data.len())
}

/// Paints a word's place black, with a margin: what Windows says of a word's box cuts a letter's
/// edge at times.
fn paint(shot: &mut Bgra, [left, top, right, bottom]: [i32; 4]) {
    let margin = (bottom.saturating_sub(top) / 4).max(3);
    let within = |at: i32, side: u32| usize::try_from(at.max(0)).unwrap_or(0).min(side as usize);
    let (x0, x1) = (
        within(left.saturating_sub(margin), shot.width),
        within(right.saturating_add(margin), shot.width),
    );
    let (y0, y1) = (
        within(top.saturating_sub(margin), shot.height),
        within(bottom.saturating_add(margin), shot.height),
    );
    let row = shot.width as usize * 4;
    for y in y0..y1 {
        if let Some(pixels) = shot.pixels.get_mut(y * row + x0 * 4..y * row + x1 * 4) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                *pixel = [0, 0, 0, 255];
            }
        }
    }
}

/// The sensitive data in a line of text, as ranges of its characters, joined where they meet.
fn sensitive(text: &[char]) -> Vec<Range<usize>> {
    let mut found = emails(text);
    found.extend(numbers(text));
    found.extend(credentials(text));
    found.retain(|range| range.start < range.end);
    found.sort_by_key(|range| range.start);
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match joined.last_mut() {
            Some(last) if range.start < last.end => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// E-mail addresses. Windows puts a space beside the `@` at times, so one is allowed there.
fn emails(text: &[char]) -> Vec<Range<usize>> {
    let part = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    (0..text.len())
        .filter(|at| text[*at] == '@')
        .filter_map(|at| {
            let mut start = at;
            if start > 1 && text[start - 1] == ' ' {
                start -= 1;
            }
            while start > 0 && part(text[start - 1]) {
                start -= 1;
            }
            let mut from = at + 1;
            if text.get(from) == Some(&' ') {
                from += 1;
            }
            let mut end = from;
            while end < text.len() && part(text[end]) {
                end += 1;
            }
            let named = text[start..at].iter().any(|c| part(*c));
            let domain =
                text[from..end].contains(&'.') && text[from..end].iter().any(|c| c.is_alphabetic());
            (named && domain).then_some(start..end)
        })
        .collect()
}

/// What follows the name of a credential and `:` or `=`, to the end of the line, and every word with
/// the shape of a key.
fn credentials(text: &[char]) -> Vec<Range<usize>> {
    // One character for one, so that a place in it is the same place in the text.
    let lower: Vec<char> = text
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut found = Vec::new();
    for name in SECRET_WORDS {
        let name: Vec<char> = name.chars().collect();
        for at in 0..lower.len() {
            if !lower[at..].starts_with(&name) {
                continue;
            }
            let after = at + name.len();
            let sign = after + lower[after..].iter().take_while(|c| **c == ' ').count();
            if matches!(lower.get(sign), Some(':' | '=')) {
                let value = sign + 1;
                found.push(
                    value + lower[value..].iter().take_while(|c| **c == ' ').count()..lower.len(),
                );
            }
        }
    }
    let mut start = 0;
    for word in text.split(|c| *c == ' ') {
        let end = start + word.len();
        if holds_a_secret(&word.iter().collect::<String>()) {
            found.push(start..end);
        }
        start = end + 1;
    }
    found
}

/// A run of digits in the text, and the characters between it and the next one.
struct Group {
    at: Range<usize>,
    digits: String,
}

/// Cards, CPF, CNPJ and telephones.
fn numbers(text: &[char]) -> Vec<Range<usize>> {
    let groups = digit_groups(text);
    let mut found = Vec::new();
    for first in 0..groups.len() {
        // The longest of them (a telephone with its country and area) has six groups.
        for last in first..groups.len().min(first + 6) {
            let run = &groups[first..=last];
            let between: Vec<String> = run
                .windows(2)
                .map(|pair| text[pair[0].at.end..pair[1].at.start].iter().collect())
                .collect();
            if between.last().is_some_and(|b| {
                b.is_empty() || b.len() > 3 || !b.chars().all(|c| " .-/()".contains(c))
            }) {
                break;
            }
            let before: String = text[run[0].at.start.saturating_sub(2)..run[0].at.start]
                .iter()
                .collect();
            if is_number_of_a_person(run, &between, &before) {
                let mut start = run[0].at.start;
                while start > 0 && "+(".contains(text[start - 1]) {
                    start -= 1;
                }
                found.push(start..run[run.len() - 1].at.end);
            }
        }
    }
    found
}

/// The runs of digits. In a word that is mostly digits a letter Windows reads for one (`O`, `l`, `S`,
/// `B`) counts as that digit.
fn digit_groups(text: &[char]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut start = 0;
    for word in text.split(|c| *c == ' ') {
        let digits = word.iter().filter(|c| c.is_ascii_digit()).count();
        let letters = word.iter().filter(|c| c.is_alphabetic()).count();
        for (n, c) in word.iter().enumerate() {
            let digit = match c {
                c if c.is_ascii_digit() => Some(*c),
                'O' | 'o' if digits > letters => Some('0'),
                'l' | 'I' if digits > letters => Some('1'),
                'S' if digits > letters => Some('5'),
                'B' if digits > letters => Some('8'),
                _ => None,
            };
            let at = start + n;
            if let Some(digit) = digit {
                match groups.last_mut() {
                    Some(group) if group.at.end == at => {
                        group.at.end += 1;
                        group.digits.push(digit);
                    }
                    _ => groups.push(Group {
                        at: at..at + 1,
                        digits: digit.to_string(),
                    }),
                }
            }
        }
        start += word.len() + 1;
    }
    groups
}

/// Whether these groups are a card, a CPF, a CNPJ or a telephone. A shape nothing else has is enough,
/// since a digit may have been read wrong; where the shape is common the check digits decide.
fn is_number_of_a_person(run: &[Group], between: &[String], before: &str) -> bool {
    let digits: String = run.iter().map(|group| group.digits.as_str()).collect();
    let sizes: Vec<usize> = run.iter().map(|group| group.digits.len()).collect();
    let between: Vec<&str> = between.iter().map(String::as_str).collect();
    let spaced = |signs: &[&str]| between.iter().all(|b| signs.contains(b));
    let card = match sizes.as_slice() {
        [4, 4, 4, 4] | [4, 4, 4, 4, 1..=3] => spaced(&[" ", "-", "."]),
        [4, 6, 5] | [4, 6, 4] => spaced(&[" ", "-"]) && luhn(&digits),
        [13..=19] => luhn(&digits),
        _ => false,
    };
    let cpf = match (sizes.as_slice(), between.as_slice()) {
        ([3, 3, 3, 2], [".", ".", "-"]) => true,
        ([3, 3, 3, 2] | [9, 2] | [11], _) => check_digits(&digits, 11),
        _ => false,
    };
    let cnpj = match (sizes.as_slice(), between.as_slice()) {
        ([2, 3, 3, 4, 2], [".", ".", "/", "-"]) => true,
        ([2, 3, 3, 4, 2] | [8, 4, 2] | [12, 2] | [14], _) => check_digits(&digits, 14),
        _ => false,
    };
    let abroad = before.ends_with('+') || before.ends_with("+(");
    let area = before.ends_with('(') && between.first().is_some_and(|b| b.starts_with(')'));
    let telephone = (abroad && (8..=15).contains(&digits.len()))
        || (area && sizes[0] <= 3 && (8..=11).contains(&digits.len()))
        || matches!(sizes.as_slice(), [2, 5, 4] if run[1].digits.starts_with('9') && spaced(&[" ", "-"]))
        || (sizes == [5, 4] && digits.starts_with('9') && spaced(&["-"]));
    card || cpf || cnpj || telephone
}

/// The check every card number passes.
fn luhn(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(n, b)| {
            let digit = u32::from(b - b'0');
            match (n % 2, digit * 2) {
                (0, _) => digit,
                (_, twice) if twice > 9 => twice - 9,
                (_, twice) => twice,
            }
        })
        .sum();
    sum.is_multiple_of(10) && digits.bytes().any(|b| b != b'0')
}

/// Whether the last two of `length` digits are the check digits of a CPF (11) or a CNPJ (14).
fn check_digits(digits: &str, length: usize) -> bool {
    let digits: Vec<u32> = digits.bytes().map(|b| u32::from(b - b'0')).collect();
    // The weights go up from the right: to 9 and again from 2 in a CNPJ, without an end in a CPF.
    let turn = if length == 14 { 8 } else { 10 };
    digits.len() == length
        && digits.iter().any(|d| *d != digits[0])
        && (length - 2..length).all(|checked| {
            let sum: u32 = digits[..checked]
                .iter()
                .rev()
                .zip((0..turn).cycle())
                .map(|(digit, n)| digit * (n + 2))
                .sum();
            let rest = sum % 11;
            digits[checked] == if rest < 2 { 0 } else { 11 - rest }
        })
}

/// Whether a text carries the shape of a credential's VALUE: a credential's name followed by
/// `:` or `=` and something, a prefix that keys of well-known services begin with, or a run of
/// 24 or more letters, digits, `-`, `_`, `+`, `/` that mixes letters and digits. A sentence that
/// only speaks of tokens or passwords is not one, and neither is a run of hexadecimal digits
/// alone (the ids and hashes Motus itself gives). Shapes, not proof.
pub(crate) fn holds_a_secret(text: &str) -> bool {
    let lower = text.to_lowercase();
    let named = SECRET_WORDS.iter().any(|word| {
        lower.match_indices(word).any(|(at, _)| {
            let rest = lower[at + word.len()..].trim_start();
            rest.strip_prefix([':', '='])
                .is_some_and(|value| !value.trim().is_empty())
        })
    });
    // Built from pieces so that no credential-shaped literal stands in the source.
    let prefixes = [
        ["sk", "-"].concat(),
        ["ghp", "_"].concat(),
        ["gho", "_"].concat(),
        ["xox", "b-"].concat(),
        ["AK", "IA"].concat(),
        ["ey", "J"].concat(),
        ["-----", "BEGIN"].concat(),
    ];
    let prefixed = text.split_whitespace().any(|word| {
        prefixes
            .iter()
            .any(|prefix| word.starts_with(prefix.as_str()) && word.len() >= prefix.len() + 8)
    });
    let long_run = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "-_+/".contains(c)))
        .any(|run| {
            run.len() >= 24
                && run.chars().any(|c| c.is_ascii_digit())
                && run.chars().any(|c| c.is_ascii_alphabetic())
                && !run.contains('/')
                && !run.chars().all(|c| c.is_ascii_hexdigit())
        });
    named || prefixed || long_run
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with every covered character shown as `#`.
    fn masked(text: &str) -> String {
        let mut chars: Vec<char> = text.chars().collect();
        for range in sensitive(&chars.clone()) {
            chars[range].fill('#');
        }
        chars.into_iter().collect()
    }

    #[test]
    fn each_known_shape_is_covered_whole() {
        for (text, left) in [
            (
                "write to ana.silva@example.com now",
                "write to ##################### now",
            ),
            (
                "write to ana @ example.com now",
                "write to ################# now",
            ),
            (
                "card 4111 1111 1111 1111 ends",
                "card ################### ends",
            ),
            ("card 4111111111111111", "card ################"),
            ("CPF 529.982.247-25", "CPF ##############"),
            ("CPF 52998224725", "CPF ###########"),
            // A digit read wrong, and letters read for digits: the shape is enough.
            ("CPF 529.982.247-26", "CPF ##############"),
            ("CPF S29.982.247-2S", "CPF ##############"),
            ("CNPJ 11.222.333/0001-81", "CNPJ ##################"),
            ("CNPJ 11222333000181", "CNPJ ##############"),
            ("call +55 11 91234-5678", "call #################"),
            ("call (11) 91234-5678", "call ###############"),
            ("call 11 91234-5678", "call #############"),
            ("call 91234-5678", "call ##########"),
            // Accents before it do not move its place.
            ("até amanhã José a@b.com", "até amanhã José #######"),
            ("Password: two words", "Password: #########"),
            ("senha = x1", "senha = ##"),
        ] {
            assert_eq!(masked(text), left);
        }
    }

    #[test]
    fn what_has_no_such_shape_stays() {
        for text in [
            "",
            "@",
            "meet @ 5.30",
            "a@b",
            "2026-12-18 14:10:38",
            "R$ 1.234.567,89",
            "0.3.6-rc.50",
            "CPF 52998224726",
            "11111111111",
            "order 1234567890123",
            "the password is asked below",
            "7 + 52 = 59",
        ] {
            assert_eq!(masked(text), text);
        }
    }

    #[test]
    fn a_key_is_covered_in_the_middle_of_a_line() {
        // Built here, so that no credential-shaped literal stands in the source.
        let key = ["gh", "p_", "a1B2c3D4e5"].concat();
        let hidden = "#".repeat(key.len());
        assert_eq!(
            masked(&format!("use {key} here")),
            format!("use {hidden} here")
        );
    }

    #[test]
    fn a_covered_word_is_black_and_the_next_one_untouched() {
        let word = |text: &str, place| Word {
            text: text.to_owned(),
            place,
        };
        let words = [
            word("mail", [0, 10, 20, 20]),
            word("a@example.com", [40, 10, 80, 20]),
        ];
        let (places, data) = places(&words);
        assert_eq!(
            (places.as_slice(), data),
            ([[40, 10, 80, 20]].as_slice(), 1)
        );
        let mut shot = Bgra {
            width: 100,
            height: 30,
            pixels: vec![200; 100 * 30 * 4],
        };
        paint(&mut shot, places[0]);
        let at = |x: usize, y: usize| shot.pixels[(y * 100 + x) * 4];
        assert_eq!((at(10, 15), at(60, 15), at(37, 7)), (200, 0, 0));
        assert_eq!((at(36, 15), at(60, 6), at(60, 23)), (200, 200, 200));
        // Past every edge of the picture.
        paint(&mut shot, [-50, -50, 5000, 5000]);
        assert!(shot.pixels.as_chunks::<4>().0.iter().all(|p| p[0] == 0));
    }
}
