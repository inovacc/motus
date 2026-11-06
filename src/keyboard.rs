//! Physical keyboard geometry: where each character's key is, which finger reaches it, which
//! keys are neighbours, and which characters take a dead key first. Motus still *sends*
//! characters as Unicode, so the text produced never depends on the layout; the layout only
//! shapes timing and the plausible typos.
//!
//! Geometry is in key units (one key width). Rows are y = 0 (numbers) to 3 (bottom letters),
//! the space bar is row 4. Each row starts at its real stagger offset.

use std::collections::HashMap;

/// A supported physical layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutId {
    Us,
    Abnt2,
    Es,
}

impl LayoutId {
    /// The layout for a Windows language id (the low word of an HKL). Unknown languages fall
    /// back to US geometry, which only affects timing and typo neighbours.
    pub fn from_lang_id(lang: u16) -> Self {
        match lang {
            0x0416 => Self::Abnt2,
            // Spanish: Spain (traditional and modern), Mexico and the other Spanish locales.
            l if l & 0x3FF == 0x0A => Self::Es,
            _ => Self::Us,
        }
    }
}

/// Which finger, numbered 0..=9 from the left pinky to the right pinky; 4 and 5 are thumbs.
pub type Finger = u8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    /// Centre of the key, in key units.
    pub x: f64,
    pub y: f64,
    pub finger: Finger,
    pub shift: bool,
}

impl Key {
    pub fn left_hand(&self) -> bool {
        self.finger < 5
    }
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        ((self.x - x).powi(2) + (self.y - y).powi(2)).sqrt()
    }
}

/// How a character is produced: one key, or a dead key then a key.
#[derive(Debug, Clone, PartialEq)]
pub struct Strokes(pub Vec<Key>);

pub struct Layout {
    pub id: LayoutId,
    chars: HashMap<char, Strokes>,
    /// Base (unshifted) letter keys, for neighbour lookup.
    letters: Vec<(char, Key)>,
}

const SPACE: Key = Key {
    x: 7.5,
    y: 4.0,
    finger: 4,
    shift: false,
};

/// Rows as (offset, unshifted, shifted). Characters marked dead are listed in `DEAD`.
type Rows = [(f64, &'static str, &'static str); 4];

const US: Rows = [
    (0.0, "`1234567890-=", "~!@#$%^&*()_+"),
    (1.5, "qwertyuiop[]\\", "QWERTYUIOP{}|"),
    (1.75, "asdfghjkl;'", "ASDFGHJKL:\""),
    (2.25, "zxcvbnm,./", "ZXCVBNM<>?"),
];
const ABNT2: Rows = [
    (0.0, "'1234567890-=", "\"!@#$%¨&*()_+"),
    (1.5, "qwertyuiop´[", "QWERTYUIOP`{"),
    (1.75, "asdfghjklç~]", "ASDFGHJKLÇ^}"),
    (1.25, "\\zxcvbnm,.;/", "|ZXCVBNM<>:?"),
];
const ES: Rows = [
    (0.0, "º1234567890'¡", "ª!\"·$%&/()=?¿"),
    (1.5, "qwertyuiop`+", "QWERTYUIOP^*"),
    (1.75, "asdfghjklñ´ç", "ASDFGHJKLÑ¨Ç"),
    (1.25, "<zxcvbnm,.-", ">ZXCVBNM;:_"),
];

/// Dead keys and what they compose with.
const DEAD: [(char, &str, &str); 5] = [
    ('´', "aeiouAEIOU", "áéíóúÁÉÍÓÚ"),
    ('`', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
    ('^', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
    ('~', "aonAON", "ãõñÃÕÑ"),
    ('¨', "aeiouAEIOU", "äëïöüÄËÏÖÜ"),
];

/// The finger for a key centre, standard touch-typing zones.
fn finger_at(x: f64) -> Finger {
    match x {
        x if x < 2.8 => 0,
        x if x < 3.8 => 1,
        x if x < 4.8 => 2,
        x if x < 6.8 => 3,
        x if x < 8.8 => 6,
        x if x < 9.8 => 7,
        x if x < 10.8 => 8,
        _ => 9,
    }
}

impl Layout {
    pub fn new(id: LayoutId) -> Self {
        let rows = match id {
            LayoutId::Us => &US,
            LayoutId::Abnt2 => &ABNT2,
            LayoutId::Es => &ES,
        };
        let dead_keys: &[char] = match id {
            LayoutId::Us => &[],
            LayoutId::Abnt2 => &['´', '`', '^', '~', '¨'],
            LayoutId::Es => &['´', '`', '^', '¨'],
        };
        let mut chars = HashMap::new();
        let mut letters = Vec::new();
        let mut dead = HashMap::new();
        for (row, (offset, base, shifted)) in rows.iter().enumerate() {
            for (shift, keys) in [(false, base), (true, shifted)] {
                for (i, c) in keys.chars().enumerate() {
                    let x = offset + i as f64 + 0.5;
                    let key = Key {
                        x,
                        y: row as f64,
                        finger: finger_at(x),
                        shift,
                    };
                    if dead_keys.contains(&c) {
                        dead.insert(c, key);
                    } else {
                        chars.entry(c).or_insert_with(|| Strokes(vec![key]));
                        if !shift && c.is_alphabetic() {
                            letters.push((c, key));
                        }
                    }
                }
            }
        }
        chars.insert(' ', Strokes(vec![SPACE]));
        for (mark, bases, composed) in DEAD {
            let Some(dead_key) = dead.get(&mark) else {
                continue;
            };
            for (b, c) in bases.chars().zip(composed.chars()) {
                if chars.contains_key(&c) {
                    continue;
                }
                if let Some(Strokes(base)) = chars.get(&b).cloned() {
                    let mut strokes = vec![*dead_key];
                    strokes.extend(base);
                    chars.insert(c, Strokes(strokes));
                }
            }
        }
        Self { id, chars, letters }
    }

    /// The strokes for `c`, `None` when the layout cannot type it directly.
    pub fn strokes(&self, c: char) -> Option<&Strokes> {
        self.chars.get(&c)
    }

    /// The letters whose keys touch `c`'s key (centres within 1.3 key widths), in the same
    /// case as `c`. Empty for characters that are not single-key letters.
    pub fn neighbours(&self, c: char) -> Vec<char> {
        let lower = c.to_lowercase().next().unwrap_or(c);
        let Some(&(_, key)) = self.letters.iter().find(|(l, _)| *l == lower) else {
            return Vec::new();
        };
        self.letters
            .iter()
            .filter(|(l, k)| *l != lower && k.distance(key.x, key.y) <= 1.3)
            .map(|(l, _)| {
                if c.is_uppercase() {
                    l.to_uppercase().next().unwrap_or(*l)
                } else {
                    *l
                }
            })
            .collect()
    }

    /// Where finger `f` rests in touch typing.
    pub fn home(&self, f: Finger) -> (f64, f64) {
        match f {
            4 | 5 => (SPACE.x, SPACE.y),
            0..=3 => (2.25 + f64::from(f), 2.0),
            _ => (8.25 + f64::from(f - 6), 2.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_map_to_layouts() {
        assert_eq!(LayoutId::from_lang_id(0x0416), LayoutId::Abnt2);
        assert_eq!(LayoutId::from_lang_id(0x0409), LayoutId::Us);
        assert_eq!(LayoutId::from_lang_id(0x0C0A), LayoutId::Es);
        assert_eq!(LayoutId::from_lang_id(0x080A), LayoutId::Es);
        assert_eq!(LayoutId::from_lang_id(0x0407), LayoutId::Us);
    }

    #[test]
    fn neighbours_follow_each_layout() {
        let us = Layout::new(LayoutId::Us);
        let mut n = us.neighbours('s');
        n.sort_unstable();
        assert_eq!(n, vec!['a', 'd', 'e', 'w', 'x', 'z']);
        assert!(us.neighbours('S').iter().all(|c| c.is_uppercase()));
        let br = Layout::new(LayoutId::Abnt2);
        assert!(br.neighbours('l').contains(&'ç'));
        assert!(!us.neighbours('l').contains(&'ç'));
        let es = Layout::new(LayoutId::Es);
        assert!(es.neighbours('l').contains(&'ñ'));
        assert!(us.neighbours('1').is_empty());
    }

    #[test]
    fn accents_need_a_dead_key_where_the_layout_has_one() {
        let br = Layout::new(LayoutId::Abnt2);
        assert_eq!(br.strokes('a').map(|s| s.0.len()), Some(1));
        assert_eq!(br.strokes('ã').map(|s| s.0.len()), Some(2));
        assert_eq!(br.strokes('É').map(|s| s.0.len()), Some(2));
        assert_eq!(br.strokes('ç').map(|s| s.0.len()), Some(1));
        let es = Layout::new(LayoutId::Es);
        assert_eq!(es.strokes('ñ').map(|s| s.0.len()), Some(1));
        assert_eq!(es.strokes('á').map(|s| s.0.len()), Some(2));
        assert!(es.strokes('ã').is_none());
        let us = Layout::new(LayoutId::Us);
        assert!(us.strokes('é').is_none());
        assert!(us.strokes('?').is_some_and(|s| s.0[0].shift));
    }

    #[test]
    fn fingers_follow_touch_typing() {
        let us = Layout::new(LayoutId::Us);
        let f = |c| us.strokes(c).map(|s| s.0[0].finger);
        assert_eq!(f('a'), Some(0));
        assert_eq!(f('f'), Some(3));
        assert_eq!(f('g'), Some(3));
        assert_eq!(f('h'), Some(6));
        assert_eq!(f(';'), Some(9));
        assert_eq!(f(' '), Some(4));
        assert_eq!(us.home(3), (5.25, 2.0));
        assert_eq!(us.home(6), (8.25, 2.0));
        assert_eq!(us.home(9), (11.25, 2.0));
    }
}
