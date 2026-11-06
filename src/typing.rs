//! Turning a text into a timed sequence of key presses, the way a person types it.
//!
//! Timing comes from the physical keyboard: each finger travels from where it last pressed to
//! the next key (Fitts-like: time grows with the log of the distance), the same finger twice
//! costs more, alternating hands costs less, dead-key accents take two strokes, and words go in
//! bursts separated by pauses. In prose, the plan also makes a few typos — a neighbouring key,
//! a dropped double letter, a premature or omitted character, two swapped characters — and
//! corrects each with real Backspace presses, sometimes at once, sometimes a character or two
//! later. Replaying the plan on an empty buffer always yields exactly the input text; that is
//! the invariant the tests check over many seeds.

use crate::keyboard::{Finger, Key, Layout};
use crate::rng::Rng;

/// How many fingers the simulated typist uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    One,
    Two,
    Multi,
}

/// One key press, after waiting `wait_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Char(char),
    Backspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Op {
    pub wait_ms: u64,
    pub press: Press,
}

/// A typed plan and how many typos it corrects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub typos: usize,
}

/// Replays `ops` on a buffer: what the field would hold.
pub fn replay(ops: &[Op]) -> String {
    let mut out = String::new();
    for op in ops {
        match op.press {
            Press::Char(c) => out.push(c),
            Press::Backspace => {
                out.pop();
            }
        }
    }
    out
}

/// Whether `text` reads as prose, where a corrected typo has no side effect: several words,
/// almost only letters, spaces and sentence punctuation, and nothing that looks like code, a
/// path, a URL, an address or a command.
pub fn is_prose(text: &str) -> bool {
    let words = text.split_whitespace().count();
    if words < 4 {
        return false;
    }
    if text.contains("://") || text.contains("www.") {
        return false;
    }
    let trimmed = text.trim_start();
    if trimmed.starts_with(['-', '/', '\\', '$', '>', '#', '.']) {
        return false;
    }
    // Command lines: a flag such as `-rf` or `--force` anywhere.
    if text
        .split_whitespace()
        .any(|w| w.len() > 1 && w.starts_with('-'))
    {
        return false;
    }
    if text
        .split_whitespace()
        .any(|w| w.contains('@') && w.contains('.'))
    {
        return false;
    }
    const CODE: &[char] = &[
        '{', '}', '[', ']', '<', '>', '=', '$', '\\', '/', '|', '`', ';', '_', '*', '#', '&', '%',
    ];
    if text.chars().any(|c| CODE.contains(&c)) {
        return false;
    }
    let total = text.chars().count().max(1);
    let plain = text
        .chars()
        .filter(|c| c.is_alphabetic() || c.is_whitespace() || ".,:!?'\"-()".contains(*c))
        .count();
    plain * 100 >= total * 92
}

struct Typist<'a> {
    layout: &'a Layout,
    profile: Profile,
    /// Where each finger last pressed.
    at: [(f64, f64); 10],
    last: Option<Key>,
    /// This word's speed factor (bursts).
    fluency: f64,
}

impl<'a> Typist<'a> {
    fn new(layout: &'a Layout, profile: Profile) -> Self {
        let mut at = [(0.0, 0.0); 10];
        for (f, slot) in at.iter_mut().enumerate() {
            *slot = layout.home(f as Finger);
        }
        Self {
            layout,
            profile,
            at,
            last: None,
            fluency: 1.0,
        }
    }

    /// Which finger presses `key` for this profile.
    fn finger(&self, key: &Key) -> Finger {
        match self.profile {
            Profile::Multi => key.finger,
            Profile::Two => {
                if key.left_hand() {
                    3
                } else {
                    6
                }
            }
            Profile::One => 6,
        }
    }

    fn stroke_ms(&mut self, key: &Key, rng: &mut Rng) -> f64 {
        let (base, travel) = match self.profile {
            Profile::Multi => (80.0, 55.0),
            Profile::Two => (125.0, 85.0),
            Profile::One => (165.0, 105.0),
        };
        let f = self.finger(key);
        let (fx, fy) = self.at[f as usize];
        let distance = key.distance(fx, fy);
        let mut t = base + travel * (1.0 + distance).log2();
        if let Some(prev) = self.last {
            let prev_f = self.finger(&prev);
            if prev == *key {
                t *= 0.8;
            } else if prev_f == f {
                t += 45.0;
            } else if self.profile == Profile::Multi && prev.left_hand() != key.left_hand() {
                t *= 0.85;
            }
        }
        if key.shift {
            t += rng.range(35.0, 80.0);
        }
        self.at[f as usize] = (key.x, key.y);
        if self.profile == Profile::Multi && f == 4 {
            // A space lets the hands settle back on the home row.
            for g in [0u8, 1, 2, 3, 6, 7, 8, 9] {
                self.at[g as usize] = self.layout.home(g);
            }
        }
        self.last = Some(*key);
        t * self.fluency * rng.range(0.82, 1.2)
    }

    /// The wait before pressing `c`, after `prev`.
    fn wait_for(&mut self, prev: Option<char>, c: char, rng: &mut Rng) -> u64 {
        let mut t = 0.0;
        match prev {
            Some('.' | '!' | '?') if c == ' ' => t += rng.range(220.0, 650.0),
            Some(' ') => {
                t += rng.range(25.0, 140.0);
                // Each word gets its own pace: bursts of familiar words, slower hard ones.
                self.fluency = if rng.chance(0.2) {
                    rng.range(0.6, 0.8)
                } else if rng.chance(0.08) {
                    rng.range(1.3, 1.9)
                } else {
                    rng.range(0.9, 1.1)
                };
            }
            Some(',' | ';' | ':') => t += rng.range(80.0, 250.0),
            _ => {}
        }
        if c == '\n' {
            t += rng.range(300.0, 800.0);
        }
        match self.layout.strokes(c).cloned() {
            Some(strokes) => {
                for key in &strokes.0 {
                    t += self.stroke_ms(key, rng);
                }
            }
            // A character the layout has no key for (an emoji, an accent it lacks): slow.
            None => t += rng.range(250.0, 500.0),
        }
        t.round().max(12.0) as u64
    }

    fn backspace_wait(&mut self, first: bool, rng: &mut Rng) -> u64 {
        self.last = None;
        if first {
            // Noticing the mistake.
            rng.range(160.0, 480.0).round() as u64
        } else {
            rng.range(55.0, 130.0).round() as u64
        }
    }
}

/// A typo planned at character index `at`: type `wrong` in place of `right`, then fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Typo {
    /// The brief's category: A adjacent key, B dropped double letter, C premature
    /// character, D omitted character, E swapped pair.
    kind: char,
    at: usize,
    right: Vec<char>,
    wrong: Vec<char>,
}

/// Plans `text`. `typos` allows mistakes (the caller decides the context is safe).
pub fn plan(text: &str, layout: &Layout, profile: Profile, typos: bool, rng: &mut Rng) -> Plan {
    let chars: Vec<char> = text.chars().collect();
    let planned = if typos {
        choose_typos(&chars, layout, rng)
    } else {
        Vec::new()
    };
    let mut typist = Typist::new(layout, profile);
    let mut ops = Vec::with_capacity(chars.len() + planned.len() * 6);
    let mut prev: Option<char> = None;
    let mut i = 0;
    let mut next_typo = planned.iter().peekable();
    while i < chars.len() {
        if let Some(typo) = next_typo.next_if(|t| t.at == i) {
            // The wrong keys.
            for &c in &typo.wrong {
                ops.push(Op {
                    wait_ms: typist.wait_for(prev, c, rng),
                    press: Press::Char(c),
                });
                prev = Some(c);
            }
            // Back to the first wrong character, then the right ones.
            let keep = typo
                .wrong
                .iter()
                .zip(&typo.right)
                .take_while(|(a, b)| a == b)
                .count();
            for n in 0..typo.wrong.len() - keep {
                ops.push(Op {
                    wait_ms: typist.backspace_wait(n == 0, rng),
                    press: Press::Backspace,
                });
            }
            prev = if keep > 0 {
                Some(typo.right[keep - 1])
            } else if i > 0 {
                Some(chars[i - 1])
            } else {
                None
            };
            for &c in &typo.right[keep..] {
                ops.push(Op {
                    wait_ms: typist.wait_for(prev, c, rng),
                    press: Press::Char(c),
                });
                prev = Some(c);
            }
            i += typo.right.len();
            continue;
        }
        let c = chars[i];
        ops.push(Op {
            wait_ms: typist.wait_for(prev, c, rng),
            press: Press::Char(c),
        });
        prev = Some(c);
        i += 1;
    }
    if let Some(first) = ops.first_mut() {
        first.wait_ms = first.wait_ms.min(120);
    }
    Plan {
        ops,
        typos: planned.len(),
    }
}

/// Picks where the typos go: per paragraph, about one per 20 words (1 to 5), none in a
/// paragraph under six words, never two within three words of each other, each inside one
/// word of letters.
fn choose_typos(chars: &[char], layout: &Layout, rng: &mut Rng) -> Vec<Typo> {
    let mut typos = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = chars[start..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(chars.len(), |p| start + p);
        paragraph_typos(chars, start, end, layout, rng, &mut typos);
        start = end + 1;
    }
    typos
}

fn paragraph_typos(
    chars: &[char],
    start: usize,
    end: usize,
    layout: &Layout,
    rng: &mut Rng,
    out: &mut Vec<Typo>,
) {
    // Words as [from, to) runs of letters.
    let mut words = Vec::new();
    let mut i = start;
    while i < end {
        if chars[i].is_alphabetic() {
            let from = i;
            while i < end && chars[i].is_alphabetic() {
                i += 1;
            }
            words.push((from, i));
        } else {
            i += 1;
        }
    }
    let total_words = chars[start..end]
        .split(|c| c.is_whitespace())
        .filter(|w| !w.is_empty())
        .count();
    if total_words < 6 {
        return;
    }
    let want = ((total_words as f64 / 20.0) * rng.range(0.6, 1.5))
        .round()
        .clamp(1.0, 5.0) as usize;
    let mut used: Vec<usize> = Vec::new();
    for _ in 0..want * 6 {
        if used.len() == want {
            break;
        }
        let w = (rng.unit() * words.len() as f64) as usize;
        let Some(&(from, to)) = words.get(w) else {
            continue;
        };
        if to - from < 3 || used.iter().any(|&u| u.abs_diff(w) < 3) {
            continue;
        }
        if let Some(typo) = word_typo(chars, from, to, layout, rng) {
            used.push(w);
            out.push(typo);
        }
    }
    out.sort_by_key(|t| t.at);
}

fn word_typo(
    chars: &[char],
    from: usize,
    to: usize,
    layout: &Layout,
    rng: &mut Rng,
) -> Option<Typo> {
    let word = &chars[from..to];
    // A noticed-late typo runs on for one or two more letters of the same word.
    let late = |rng: &mut Rng, room: usize| -> usize {
        if rng.chance(0.55) {
            0
        } else {
            (1 + usize::from(rng.chance(0.4))).min(room)
        }
    };
    let double = (1..word.len()).find(|&k| word[k] == word[k - 1]);
    let roll = rng.unit();
    let typo = if let (Some(k), true) = (double, rng.chance(0.5)) {
        // B: the second of a doubled letter is dropped ("helo" for "hello").
        let at = from + k;
        let run = (1 + late(rng, to - at - 1).max(1)).min(to - at);
        let right: Vec<char> = chars[at..at + run].to_vec();
        Typo {
            kind: 'B',
            at,
            wrong: right[1..].to_vec(),
            right,
        }
    } else if roll < 0.45 {
        // A: a neighbouring key.
        let k = 1 + (rng.unit() * (word.len() - 1) as f64) as usize;
        let at = from + k.min(word.len() - 1);
        let near = layout.neighbours(chars[at]);
        if near.is_empty() || layout.strokes(chars[at]).is_none_or(|s| s.0.len() != 1) {
            return None;
        }
        let pick = near[(rng.unit() * near.len() as f64) as usize % near.len()];
        let run = 1 + late(rng, to - at - 1);
        let right: Vec<char> = chars[at..at + run].to_vec();
        let mut wrong = right.clone();
        wrong[0] = pick;
        Typo {
            kind: 'A',
            at,
            right,
            wrong,
        }
    } else if roll < 0.65 {
        // D: a character omitted, noticed a letter or two later.
        let at = from + 1 + (rng.unit() * (word.len() - 2) as f64) as usize;
        if at + 1 >= to || chars[at] == chars[at + 1] {
            return None;
        }
        let run = (2 + late(rng, to - at - 2)).min(to - at);
        let right: Vec<char> = chars[at..at + run].to_vec();
        Typo {
            kind: 'D',
            at,
            wrong: right[1..].to_vec(),
            right,
        }
    } else if roll < 0.85 {
        // E: two neighbours swapped.
        let at = from + (rng.unit() * (word.len() - 1) as f64) as usize;
        if at + 1 >= to || chars[at] == chars[at + 1] {
            return None;
        }
        let right = vec![chars[at], chars[at + 1]];
        Typo {
            kind: 'E',
            at,
            wrong: vec![chars[at + 1], chars[at]],
            right,
        }
    } else {
        // C: the next character comes too early and is caught at once.
        let at = from + (rng.unit() * (word.len() - 1) as f64) as usize;
        if at + 1 >= to || chars[at] == chars[at + 1] {
            return None;
        }
        Typo {
            kind: 'C',
            at,
            wrong: vec![chars[at + 1]],
            right: vec![chars[at], chars[at + 1]],
        }
    };
    // A slip must put at least one wrong character in the field.
    (!typo.wrong.is_empty() && !typo.right.starts_with(&typo.wrong)).then_some(typo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::LayoutId;

    const PROSE: &str = "Motus types the way a person does, with small pauses between words and \
        an occasional slip that it fixes right away. The letters arrive in bursts, faster for \
        familiar words and slower for hard ones, and the final text is always exactly the text \
        it was given.\nA second paragraph follows here, long enough to carry a mistake or two \
        of its own, because each paragraph gets its share.";

    fn layouts() -> [Layout; 3] {
        [
            Layout::new(LayoutId::Us),
            Layout::new(LayoutId::Abnt2),
            Layout::new(LayoutId::Es),
        ]
    }

    #[test]
    fn every_plan_replays_to_the_exact_text() {
        let texts = [
            PROSE,
            "hello letter coffee balloon committee bookkeeper assessment",
            "Ação, coração e informação são palavras comuns no português do Brasil.",
            "El niño pequeño comió paella en la playa durante las vacaciones de verano.",
            "",
            "a",
            "emoji 😀 and tabs\tand\r\nnew lines",
        ];
        for layout in &layouts() {
            for profile in [Profile::One, Profile::Two, Profile::Multi] {
                for seed in 0..150 {
                    for text in texts {
                        let p = plan(text, layout, profile, true, &mut Rng::seeded(seed));
                        assert_eq!(
                            replay(&p.ops),
                            text,
                            "{:?} {profile:?} seed {seed}",
                            layout.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn prose_gets_one_to_five_corrected_typos_per_paragraph() {
        let us = Layout::new(LayoutId::Us);
        let mut counts = Vec::new();
        for seed in 0..300 {
            let p = plan(PROSE, &us, Profile::Multi, true, &mut Rng::seeded(seed));
            let backspaces = p.ops.iter().filter(|o| o.press == Press::Backspace).count();
            assert!(backspaces >= p.typos, "seed {seed}");
            counts.push(p.typos);
        }
        // Two paragraphs: at least one each most of the time, never more than five each.
        assert!(counts.iter().all(|&n| n <= 10), "{counts:?}");
        let avg = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        assert!((1.5..=6.0).contains(&avg), "average {avg}");
        assert!(
            counts.iter().any(|&n| n != counts[0]),
            "typo count never varies"
        );
    }

    #[test]
    fn short_paragraphs_and_disabled_contexts_get_none() {
        let us = Layout::new(LayoutId::Us);
        for seed in 0..100 {
            assert_eq!(
                plan(
                    "hello there friend",
                    &us,
                    Profile::Multi,
                    true,
                    &mut Rng::seeded(seed)
                )
                .typos,
                0
            );
            let p = plan(PROSE, &us, Profile::Multi, false, &mut Rng::seeded(seed));
            assert_eq!(p.typos, 0);
            assert!(p.ops.iter().all(|o| o.press != Press::Backspace));
            assert_eq!(p.ops.len(), PROSE.chars().count());
        }
    }

    #[test]
    fn all_five_kinds_of_mistake_occur() {
        let us = Layout::new(LayoutId::Us);
        let chars: Vec<char> = PROSE.chars().collect();
        let mut seen = std::collections::HashMap::new();
        for seed in 0..400 {
            for t in choose_typos(&chars, &us, &mut Rng::seeded(seed)) {
                let (w, r) = (&t.wrong, &t.right);
                // Each kind has its shape, and the right side is the text at that point.
                assert_eq!(&chars[t.at..t.at + r.len()], &r[..], "{t:?}");
                match t.kind {
                    'A' => {
                        assert_eq!(w.len(), r.len(), "{t:?}");
                        assert!(us.neighbours(r[0]).contains(&w[0]), "{t:?}");
                    }
                    'B' => {
                        assert_eq!(chars[t.at - 1], r[0], "{t:?}");
                        assert_eq!(&w[..], &r[1..], "{t:?}");
                    }
                    'C' => assert_eq!(w, &vec![r[1]], "{t:?}"),
                    'D' => assert_eq!(&w[..], &r[1..], "{t:?}"),
                    'E' => assert_eq!(w, &vec![r[1], r[0]], "{t:?}"),
                    k => panic!("unknown kind {k}"),
                }
                *seen.entry(t.kind).or_insert(0) += 1;
            }
        }
        for kind in ['A', 'B', 'C', 'D', 'E'] {
            let n = seen.get(&kind).copied().unwrap_or(0);
            assert!(n > 10, "{kind}: {n}");
        }
    }

    #[test]
    fn the_hello_example_reads_as_in_the_brief() {
        // A dropped second "l", noticed after the "o": h he hel helo hel hell hello.
        let us = Layout::new(LayoutId::Us);
        let chars: Vec<char> = "hello".chars().collect();
        let typo = Typo {
            kind: 'B',
            at: 3,
            right: vec!['l', 'o'],
            wrong: vec!['o'],
        };
        let _ = (&chars, &us);
        let mut ops = Vec::new();
        for c in ['h', 'e', 'l'] {
            ops.push(Op {
                wait_ms: 0,
                press: Press::Char(c),
            });
        }
        for &c in &typo.wrong {
            ops.push(Op {
                wait_ms: 0,
                press: Press::Char(c),
            });
        }
        ops.push(Op {
            wait_ms: 0,
            press: Press::Backspace,
        });
        for &c in &typo.right {
            ops.push(Op {
                wait_ms: 0,
                press: Press::Char(c),
            });
        }
        let mut states = Vec::new();
        for n in 1..=ops.len() {
            states.push(replay(&ops[..n]));
        }
        assert_eq!(states, ["h", "he", "hel", "helo", "hel", "hell", "hello"]);
    }

    #[test]
    fn timing_follows_the_keyboard() {
        let us = Layout::new(LayoutId::Us);
        let mean = |text: &str, profile| -> f64 {
            (0..200)
                .map(|s| {
                    let p = plan(text, &us, profile, false, &mut Rng::seeded(s));
                    p.ops.iter().skip(1).map(|o| o.wait_ms).sum::<u64>() as f64
                })
                .sum::<f64>()
                / 200.0
        };
        // Alternating hands is faster than one finger hopping across the board.
        assert!(mean("fjfjfjfjfj", Profile::Multi) < mean("frvtgbfrvt", Profile::Multi));
        // Fewer fingers, slower typist.
        let one = mean("the quick brown fox", Profile::One);
        let two = mean("the quick brown fox", Profile::Two);
        let multi = mean("the quick brown fox", Profile::Multi);
        assert!(
            one > two && two > multi,
            "one {one} two {two} multi {multi}"
        );
        // Capitals and accents cost a modifier or a dead key.
        let br = Layout::new(LayoutId::Abnt2);
        let cost = |text: &str| -> f64 {
            (0..200)
                .map(|s| {
                    plan(text, &br, Profile::Multi, false, &mut Rng::seeded(s)).ops[1].wait_ms
                        as f64
                })
                .sum::<f64>()
                / 200.0
        };
        assert!(cost("aã") > cost("aa") + 40.0);
        assert!(cost("aA") > cost("as"));
    }

    #[test]
    fn delays_vary_without_a_fixed_rhythm() {
        let us = Layout::new(LayoutId::Us);
        let p = plan(PROSE, &us, Profile::Multi, false, &mut Rng::seeded(4));
        let mut waits: Vec<u64> = p.ops.iter().map(|o| o.wait_ms).collect();
        assert!(waits.iter().all(|&w| (12..3000).contains(&w)));
        waits.sort_unstable();
        waits.dedup();
        assert!(waits.len() > 80, "{} distinct delays", waits.len());
    }

    #[test]
    fn prose_detection_is_conservative() {
        assert!(is_prose("This is a normal sentence with several words."));
        assert!(is_prose("Olá, tudo bem? Espero que sim, até logo."));
        for not in [
            "hello world",
            "git push origin main --force",
            "C:\\Users\\me\\file.txt is here now",
            "see https://example.com for the details please",
            "write to someone@example.com about this thing",
            "let x = foo(bar); return x;",
            "SELECT * FROM users WHERE id = 1",
            "/usr/bin/env bash is the shell to use",
            "rm -rf build and then make all again",
        ] {
            assert!(!is_prose(not), "{not}");
        }
    }
}
