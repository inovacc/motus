//! A grid over a picture of a window or a screen, so that anything seen in it has a name and can
//! be pointed at: `F12` is column F, row 12, and `F12.9` the bottom right ninth of that cell
//! (M-91; operator, 2026-12-18). Drawn on the picture a model reads, and on the person's
//! screen only while they ask for it (`motus grid show`, M-93).

use crate::image::Rgb;

/// The profiles, smallest to largest: up to this many screen pixels on the longer side, this many
/// cells along it. The other side gets the number that keeps a cell nearest to a square.
const PROFILES: [(u32, u32); 8] = [
    (320, 4),
    (640, 8),
    (1024, 12),
    (1366, 16),
    (1920, 20),
    (2560, 26),
    (3840, 32),
    (5120, 40),
];
/// The cells along the longer side of anything larger.
const LARGEST: u32 = 48;

const LINE: [u8; 3] = [0xE6, 0x00, 0x7A];
/// How much of a line's and of a label's ground covers the picture, of 100.
const LINE_COVERS: u32 = 45;
const LABEL_COVERS: u32 = 65;
/// The cell Motus is acting in, on the person's screen.
const LIT: [u8; 3] = [0xFF, 0x8C, 0x00];
const LIT_COVERS: u32 = 40;

/// What a question about a gridded picture is followed by.
pub const HOW_TO_NAME: &str = "A grid is drawn over this picture; it is not part of the screen. \
    Each cell shows its name in its top left corner: a column letter and a row number. When you \
    say where something is, name the cell that holds its middle, then a point and the part of the \
    cell as on a telephone's keys (1 top left, 5 the middle, 9 bottom right), for example F12.5.";

/// The grid of one size of window or screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
}

impl Grid {
    /// The grid of an area of this many screen pixels; `None` for an area with no pixel.
    pub fn of(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let longer = width.max(height);
        let along = PROFILES
            .iter()
            .find(|(up_to, _)| longer <= *up_to)
            .map_or(LARGEST, |(_, cells)| *cells);
        let cells = |side: u32| {
            let half = u64::from(longer) / 2;
            let cells = (u64::from(side) * u64::from(along) + half) / u64::from(longer);
            u32::try_from(cells).unwrap_or(LARGEST).max(1)
        };
        Some(Self {
            columns: cells(width),
            rows: cells(height),
        })
    }

    /// The middle of the named place in an area of this size; `None` for a name that is not one
    /// of this grid.
    pub fn place(self, name: &str, width: u32, height: u32) -> Option<(u32, u32)> {
        let name = name.trim();
        let (cell, part) = match name.split_once('.') {
            Some((cell, part)) => (cell, Some(part)),
            None => (name, None),
        };
        let digits = cell.find(|c: char| !c.is_ascii_alphabetic())?;
        let (letters, number) = cell.split_at(digits);
        if letters.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let column = letters
            .bytes()
            .try_fold(0u32, |sum, b| {
                sum.checked_mul(26)?
                    .checked_add(u32::from(b.to_ascii_uppercase() - b'A') + 1)
            })?
            .checked_sub(1)?;
        let row = number.parse::<u32>().ok()?.checked_sub(1)?;
        if column >= self.columns || row >= self.rows {
            return None;
        }
        // Counted in sixths of a cell: its middle is 3, the middles of its thirds 1, 3 and 5.
        let (across, down) = match part.map(str::as_bytes) {
            None => (3, 3),
            Some([digit @ b'1'..=b'9']) => {
                let part = u32::from(digit - b'1');
                (part % 3 * 2 + 1, part / 3 * 2 + 1)
            }
            Some(_) => return None,
        };
        let at = |cell: u32, sixths: u32, cells: u32, side: u32| {
            let along = (u64::from(cell) * 6 + u64::from(sixths)) * u64::from(side);
            u32::try_from(along / (u64::from(cells) * 6)).ok()
        };
        Some((
            at(column, across, self.columns, width)?,
            at(row, down, self.rows, height)?,
        ))
    }

    /// The one place of this grid an answer names, as it writes it; `None` when it names none, or
    /// more than one.
    pub fn named(self, answer: &str, (width, height): (u32, u32)) -> Option<String> {
        let mut places = answer
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .map(|word| word.trim_matches('.'))
            .filter(|word| self.place(word, width, height).is_some());
        let first = places.next()?;
        places
            .all(|other| other.eq_ignore_ascii_case(first))
            .then(|| first.to_ascii_uppercase())
    }

    /// The cell (column, row, from 0) that holds a point of an area of this size.
    pub fn cell_at(self, (x, y): (u32, u32), (width, height): (u32, u32)) -> Option<(u32, u32)> {
        let cell = |at: u32, side: u32, cells: u32| {
            (at < side)
                .then(|| u64::from(at) * u64::from(cells) / u64::from(side))
                .and_then(|cell| u32::try_from(cell).ok())
        };
        Some((cell(x, width, self.columns)?, cell(y, height, self.rows)?))
    }

    /// The grid alone, for a window laid over the screen: premultiplied `0xAARRGGBB`, with the
    /// `lit` cell filled.
    pub fn overlay(self, (width, height): (u32, u32), lit: Option<(u32, u32)>) -> Vec<u32> {
        // Drawn over black and over white: what differs is what shows through.
        let drawn = |ground: u8| {
            let mut image = Rgb {
                width,
                height,
                pixels: vec![ground; width as usize * height as usize * 3],
            };
            if let Some(cell) = lit {
                self.light(&mut image, cell);
            }
            self.draw(&mut image);
            image.pixels
        };
        let (black, white) = (drawn(0), drawn(255));
        black
            .as_chunks::<3>()
            .0
            .iter()
            .zip(white.as_chunks::<3>().0)
            .map(|(over, under)| {
                let alpha = 255 - under[1].saturating_sub(over[1]);
                let ink = |c: u8| c.min(alpha);
                u32::from_be_bytes([alpha, ink(over[0]), ink(over[1]), ink(over[2])])
            })
            .collect()
    }

    /// Fills one cell.
    fn light(self, image: &mut Rgb, (column, row): (u32, u32)) {
        let edge = |cell: u32, cells: u32, side: u32| {
            u32::try_from(u64::from(cell) * u64::from(side) / u64::from(cells)).unwrap_or(side)
        };
        let (width, height) = (image.width, image.height);
        for y in edge(row, self.rows, height)..edge(row + 1, self.rows, height) {
            for x in edge(column, self.columns, width)..edge(column + 1, self.columns, width) {
                blend(image, x, y, LIT, LIT_COVERS);
            }
        }
    }

    /// Draws the grid and the name of every cell over the picture.
    pub fn draw(self, image: &mut Rgb) {
        let (width, height) = (image.width, image.height);
        let edge = |cell: u32, cells: u32, side: u32| {
            u32::try_from(u64::from(cell) * u64::from(side) / u64::from(cells)).unwrap_or(side)
        };
        for column in 1..self.columns {
            let x = edge(column, self.columns, width);
            (0..height).for_each(|y| blend(image, x, y, LINE, LINE_COVERS));
        }
        for row in 1..self.rows {
            let y = edge(row, self.rows, height);
            (0..width).for_each(|x| blend(image, x, y, LINE, LINE_COVERS));
        }
        // One size of letter for the whole picture: the larger one when the longest name fits.
        let longest = u32::try_from(name_of(self.columns - 1, self.rows - 1).len()).unwrap_or(4);
        let size = if width / self.columns > longest * 12 + 4 && height / self.rows > 24 {
            2
        } else {
            1
        };
        for row in 0..self.rows {
            for column in 0..self.columns {
                let corner = (
                    edge(column, self.columns, width) + 1,
                    edge(row, self.rows, height) + 1,
                );
                label(image, corner, &name_of(column, row), size);
            }
        }
    }
}

/// The letters of a name beside an outline: their size, and the area this many of them take.
const NAME_SIZE: u32 = 2;

pub(crate) fn name_size(letters: usize) -> (i32, i32) {
    let wide = i32::try_from(letters).unwrap_or(0).saturating_mul(6) + 1;
    (wide.saturating_mul(2), 18)
}

/// Writes a name on a picture laid over the screen (premultiplied `0xAARRGGBB`), solid so that it is
/// read over anything. A letter with an accent is shown without it.
pub(crate) fn write_name(
    pixels: &mut [u32],
    (width, height): (u32, u32),
    (left, top): (u32, u32),
    name: &str,
) {
    let plain: String = name
        .chars()
        .map(|c| match c.to_lowercase().next().unwrap_or(c) {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'I',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'U',
            'ç' => 'C',
            'ñ' => 'N',
            c if c.is_ascii() => c.to_ascii_uppercase(),
            _ => ' ',
        })
        .collect();
    let (wide, high) = name_size(plain.len());
    let (Ok(wide), Ok(high)) = (u32::try_from(wide), u32::try_from(high)) else {
        return;
    };
    let mut image = Rgb {
        width: wide,
        height: high,
        pixels: vec![0; wide as usize * high as usize * 3],
    };
    label(&mut image, (0, 0), &plain, NAME_SIZE);
    for (n, rgb) in (0u32..).zip(image.pixels.as_chunks::<3>().0) {
        let (x, y) = (left + n % wide, top + n / wide);
        if x < width
            && y < height
            && let Some(pixel) = pixels.get_mut(y as usize * width as usize + x as usize)
        {
            *pixel = u32::from_be_bytes([0xFF, rgb[0], rgb[1], rgb[2]]);
        }
    }
}

/// The name of a cell, both counted from 0: A1, Z1, AA1.
fn name_of(column: u32, row: u32) -> String {
    let mut letters = Vec::new();
    let mut left = column + 1;
    while left > 0 {
        left -= 1;
        letters.push(char::from(b'A' + u8::try_from(left % 26).unwrap_or(0)));
        left /= 26;
    }
    let letters: String = letters.iter().rev().collect();
    format!("{letters}{}", row + 1)
}

/// Puts `covers` of 100 of a colour over one pixel; a place outside the picture is nothing.
fn blend(image: &mut Rgb, x: u32, y: u32, colour: [u8; 3], covers: u32) {
    if x >= image.width || y >= image.height {
        return;
    }
    let at = (y as usize * image.width as usize + x as usize) * 3;
    if let Some(pixel) = image.pixels.get_mut(at..at + 3) {
        for (under, over) in pixel.iter_mut().zip(colour) {
            let mixed = u32::from(*under) * (100 - covers) + u32::from(over) * covers;
            *under = u8::try_from(mixed / 100).unwrap_or(u8::MAX);
        }
    }
}

/// White letters on a dark ground, its top left corner at the place given.
fn label(image: &mut Rgb, (left, top): (u32, u32), text: &str, size: u32) {
    let letters = u32::try_from(text.len()).unwrap_or(0);
    for y in 0..9 * size {
        for x in 0..(letters * 6 + 1) * size {
            blend(image, left + x, top + y, [0, 0, 0], LABEL_COVERS);
        }
    }
    for (nth, letter) in (0u32..).zip(text.bytes()) {
        for (line, bits) in (0u32..).zip(glyph(letter)) {
            for dot in (0..5u32).filter(|dot| bits & (0b1_0000 >> dot) != 0) {
                let (x, y) = ((nth * 6 + dot + 1) * size, (line + 1) * size);
                for (dx, dy) in (0..size).flat_map(|dy| (0..size).map(move |dx| (dx, dy))) {
                    blend(image, left + x + dx, top + y + dy, [255; 3], 100);
                }
            }
        }
    }
}

/// A letter or a digit in 5 by 7 dots, a row a number, its leftmost dot the highest of 5 bits.
#[rustfmt::skip]
fn glyph(letter: u8) -> [u8; 7] {
    match letter {
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [31, 2, 4, 2, 1, 17, 14],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 30, 1, 1, 17, 14],
        b'6' => [6, 8, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 2, 12],
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [28, 18, 17, 17, 17, 18, 28],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 2, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 17, 25, 21, 19, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 21, 10],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 17, 10, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-244: an answer is read for the one place it names.
    #[test]
    fn an_answer_names_one_place_or_none() {
        let size = (1921, 1080);
        let grid = Grid::of(size.0, size.1).expect("a grid");
        let named = |answer| grid.named(answer, size);
        assert_eq!(named("F10.3").as_deref(), Some("F10.3"));
        assert_eq!(named("It is in cell f10.3.").as_deref(), Some("F10.3"));
        assert_eq!(named("F10.3 (that is, F10.3)").as_deref(), Some("F10.3"));
        assert_eq!(named("F10.3 or F10.2"), None, "two places");
        assert_eq!(named("ZZ99"), None, "not of this grid");
        assert_eq!(named("not in view"), None);
        assert_eq!(named(""), None);
        assert_eq!(named("."), None);
    }

    /// M-93: the cell under a point is the one its name leads back to, up to the last pixel.
    #[test]
    fn a_point_is_in_the_cell_whose_name_places_it() {
        let size = (1921, 1080);
        let grid = Grid::of(size.0, size.1).expect("a grid");
        for cell in [(0, 0), (5, 11), (25, 14)] {
            let at = grid
                .place(&name_of(cell.0, cell.1), size.0, size.1)
                .expect("a place");
            assert_eq!(grid.cell_at(at, size), Some(cell));
        }
        assert_eq!(grid.cell_at((1920, 1079), size), Some((25, 14)));
        assert_eq!(grid.cell_at((1921, 0), size), None, "one past the last");
        assert_eq!(grid.cell_at((0, 1080), size), None);
    }

    /// M-93: between its lines the grid on the screen is clear, and the lit cell is not.
    #[test]
    fn the_grid_on_the_screen_lets_the_window_through() {
        let size = (640, 480);
        let grid = Grid::of(size.0, size.1).expect("a grid");
        let at = |pixels: &[u32], x: usize, y: usize| pixels[y * 640 + x];
        let plain = grid.overlay(size, None);
        assert_eq!(plain.len(), 640 * 480);
        let (x, y) = grid.place("B2", size.0, size.1).expect("a place");
        let (x, y) = (x as usize, y as usize);
        assert_eq!(at(&plain, x, y), 0, "the middle of a cell");
        let line = at(&plain, 80, y);
        assert!((1..255).contains(&(line >> 24)), "a line: {line:08x}");
        let lit = grid.overlay(size, Some((1, 1)));
        assert!(at(&lit, x, y) >> 24 > 90, "{:08x}", at(&lit, x, y));
        assert_eq!(at(&lit, x + 80, y), 0, "the next cell stays clear");
        // Premultiplied: no colour is more than its alpha.
        assert!(lit.iter().all(|p| {
            let [a, r, g, b] = p.to_be_bytes();
            r <= a && g <= a && b <= a
        }));
    }

    #[test]
    fn every_size_has_its_profile_and_cells_near_a_square() {
        for (width, height, columns, rows) in [
            (1, 1, 4, 4),
            (320, 200, 4, 3),
            (321, 200, 8, 5),
            (1366, 768, 16, 9),
            (1920, 1080, 20, 11),
            (1921, 1080, 26, 15),
            (1080, 1920, 11, 20),
            (3840, 2160, 32, 18),
            (5120, 1440, 40, 11),
            (5121, 1440, 48, 13),
            (u32::MAX, 1, 48, 1),
        ] {
            let grid = Grid::of(width, height).expect("a size with pixels");
            assert_eq!(
                (grid.columns, grid.rows),
                (columns, rows),
                "{width}x{height}"
            );
        }
        assert_eq!(Grid::of(0, 10), None);
        assert_eq!(Grid::of(10, 0), None);
    }

    #[test]
    fn a_name_gives_the_middle_of_its_cell_or_of_its_part_and_any_other_text_gives_nothing() {
        let grid = Grid {
            columns: 28,
            rows: 10,
        };
        let at = |name: &str| grid.place(name, 2800, 1000);
        assert_eq!(at("A1"), Some((50, 50)));
        assert_eq!(at(" c7 "), Some((250, 650)));
        assert_eq!(at("AB10"), Some((2750, 950)));
        assert_eq!(at("C7.1"), Some((216, 616)));
        assert_eq!(at("C7.5"), Some((250, 650)));
        assert_eq!(at("C7.9"), Some((283, 683)));
        for wrong in [
            "",
            ".",
            "A",
            "1",
            "A0",
            "A11",
            "AC1",
            "C7.",
            "C7.0",
            "C7.10",
            "C-7",
            "C7x",
            "Ñ1",
            "+1",
            "A+1",
            "ZZZZZZZZZZZ1",
            "A99999999999",
        ] {
            assert_eq!(at(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_cell_drawn_has_a_name_that_leads_back_into_it() {
        for (width, height) in [(7, 5), (640, 480), (2560, 1440), (5200, 1440)] {
            let grid = Grid::of(width, height).expect("a size with pixels");
            for row in 0..grid.rows {
                for column in 0..grid.columns {
                    let name = name_of(column, row);
                    let (x, y) = grid
                        .place(&name, width, height)
                        .expect("a cell of the grid");
                    assert_eq!(
                        (x * grid.columns / width, y * grid.rows / height),
                        (column, row),
                        "{name} of {width}x{height}"
                    );
                }
            }
        }
    }

    #[test]
    fn drawing_marks_the_lines_and_the_names_and_keeps_the_size() {
        let plain = Rgb {
            width: 400,
            height: 200,
            pixels: vec![200; 400 * 200 * 3],
        };
        let mut drawn = plain.clone();
        Grid {
            columns: 4,
            rows: 2,
        }
        .draw(&mut drawn);
        assert_eq!(drawn.pixels.len(), plain.pixels.len());
        let at = |x: usize, y: usize| &drawn.pixels[(y * 400 + x) * 3..][..3];
        assert_ne!(at(100, 50), [200; 3], "a line between two columns");
        assert_ne!(at(50, 100), [200; 3], "a line between two rows");
        assert_ne!(at(2, 2), [200; 3], "the ground of a name");
        assert_eq!(
            at(50, 50),
            [200; 3],
            "the middle of a cell is the picture's"
        );
        // A picture smaller than a name is drawn on without a panic.
        let mut tiny = Rgb {
            width: 2,
            height: 1,
            pixels: vec![0; 6],
        };
        Grid {
            columns: 4,
            rows: 4,
        }
        .draw(&mut tiny);
    }
}
