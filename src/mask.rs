//! The mask over personal data and secrets in a picture (BACKLOG M-96; operator, 2026-12-18): the text
//! Windows reads in it is compared with a fixed list, on this machine and with no model, and what it
//! finds is replaced by a pattern before the picture is made smaller, answered, saved or sent. It
//! looks blurred and is made from the place and the colour beside it: nothing of
//! what was there stays in it. There is no setting that turns it off.
//!
//! Two ways to find a datum: the name of its field ([`ANYWHERE`], [`WHOLE`]), which covers what follows it
//! however it was read, and its own shape (an e-mail address, a card, a CPF, a CNPJ, a telephone, a
//! key). A name or an address inside a sentence has neither and stays visible.

use std::ops::Range;
use std::time::{Duration, Instant};

use win32::capture::Bgra;
use win32::ocr::{Line, OcrError, Word};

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

/// The names of fields that hold personal data or a secret, in English, Spanish and Portuguese, found
/// also at the end of a longer name ("Your passport number:").
const ANYWHERE: &[&str] = &[
    // Who the person is.
    "full name",
    "first name",
    "last name",
    "surname",
    "nombre completo",
    "apellido",
    "apellidos",
    "nome completo",
    "sobrenome",
    "passport",
    "passport number",
    "passport no",
    "pasaporte",
    "numero de pasaporte",
    "passaporte",
    "numero do passaporte",
    "cpf",
    "cnpj",
    "cpf/cnpj",
    "dni",
    "nie",
    "nif",
    "cuit",
    "cuil",
    "curp",
    "rfc",
    "ssn",
    "social security",
    "social security number",
    "seguro social",
    "national id",
    "id number",
    "identity document",
    "documento de identidad",
    "documento de identidade",
    "identidad",
    "identidade",
    "cedula",
    "tax id",
    "ein",
    "pis",
    "nis",
    "titulo de eleitor",
    "titulo eleitoral",
    "voter id",
    "driver license",
    "driving licence",
    "driver's license",
    "driver license number",
    "licencia de conducir",
    "cnh",
    "date of birth",
    "birth date",
    "birthday",
    "dob",
    "fecha de nacimiento",
    "data de nascimento",
    "nascimento",
    "place of birth",
    "lugar de nacimiento",
    "local de nascimento",
    "naturalidade",
    "mother's name",
    "father's name",
    "mother's maiden name",
    "nombre de la madre",
    "nombre del padre",
    "nome da mae",
    "nome do pai",
    "filiacao",
    "license plate",
    "matricula",
    "placa",
    "signature",
    "firma",
    "assinatura",
    // Where to find them.
    "home address",
    "street address",
    "billing address",
    "shipping address",
    "direccion",
    "domicilio",
    "endereco",
    "logradouro",
    "zip code",
    "postal code",
    "postcode",
    "codigo postal",
    "cep",
    "e-mail",
    "email",
    "e-mail address",
    "correo",
    "correo electronico",
    "phone",
    "phone number",
    "telephone",
    "mobile",
    "telefono",
    "telefone",
    "celular",
    "whatsapp",
    // Money.
    "card",
    "card number",
    "credit card",
    "debit card",
    "tarjeta",
    "numero de tarjeta",
    "cartao",
    "numero do cartao",
    "cvv",
    "cvc",
    "security code",
    "codigo de seguridad",
    "codigo de seguranca",
    "expiry",
    "expiry date",
    "expiration date",
    "valid thru",
    "vencimiento",
    "validade",
    "account number",
    "numero de cuenta",
    "numero da conta",
    "conta corrente",
    "iban",
    "routing number",
    "agencia",
    "pix",
    "chave pix",
    "clave pix",
    // Health.
    "health plan",
    "insurance number",
    "medical record",
    "diagnosis",
    "plan de salud",
    "diagnostico",
    "plano de saude",
    "carteirinha",
    "cartao sus",
    "blood type",
    "tipo de sangre",
    "tipo sanguineo",
    // Access.
    "username",
    "user name",
    "usuario",
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "contrasena",
    "clave",
    "senha",
    "pin",
    "otp",
    "one-time code",
    "verification code",
    "codigo de verificacion",
    "codigo de verificacao",
    "recovery code",
    "codigo de recuperacion",
    "codigo de recuperacao",
    "security answer",
    "respuesta de seguridad",
    "resposta de seguranca",
    "token",
    "secret",
    "api key",
    "private key",
    "seed phrase",
];

/// Names of fields that are common words too: only when they are the field's whole name ("Name:", and
/// not "File name:").
const WHOLE: &[&str] = &[
    "name",
    "nombre",
    "nome",
    "address",
    "rg",
    "id",
    "account",
    "cuenta",
    "conta",
    "user",
    "login",
    "zip",
    "tel",
    "cell",
    "document",
    "documento",
    "city of birth",
];

/// The names of a secret the person types. A page shows it in clear when its eye is pressed, and then
/// Windows no longer says that its field is a password's (BUG-313).
const PASSWORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "contrasena",
    "clave",
    "senha",
    "pin",
];

/// What follows one of [`PASSWORDS`] and is a part of the name: "Contraseña actual", "Senha atual".
const AFTER: &[&str] = &[
    "again",
    "confirmation",
    "actual",
    "nueva",
    "nuevo",
    "anterior",
    "antigua",
    "de nuevo",
    "otra vez",
    "de acceso",
    "atual",
    "nova",
    "novo",
    "antiga",
    "novamente",
    "de acesso",
];

/// Words before the name of a field in its label that leave it the name of that field: "Confirm your
/// new password". "Show password" and "Forgot your password?" are not labels of a field.
const BEFORE: &[&str] = &[
    "your",
    "the",
    "current",
    "new",
    "old",
    "previous",
    "enter",
    "re-enter",
    "type",
    "retype",
    "repeat",
    "confirm",
    "tu",
    "su",
    "la",
    "el",
    "actual",
    "nueva",
    "nuevo",
    "anterior",
    "antigua",
    "ingresa",
    "ingrese",
    "introduce",
    "introduzca",
    "escribe",
    "escriba",
    "repite",
    "repita",
    "repetir",
    "confirma",
    "confirme",
    "confirmar",
    "sua",
    "seu",
    "a",
    "o",
    "atual",
    "nova",
    "novo",
    "antiga",
    "digite",
    "insira",
];

/// The widest piece read at once, and how much of it the next one repeats, so that a datum on the
/// edge is whole in one of them.
const PIECE: u32 = 3_000;
const REPEATED: u32 = 600;

/// Covers the sensitive data in `shot`, and answers how many places were covered. `Err` when the text
/// could not be read, or not all of it: such a picture is never given.
///
/// It is read twice, as it is and twice as large: Windows reads small text wrong and skips lines of
/// it, and not the same ones each time (measured 2026-12-18, `how_small_text_is_read`).
/// The two readings are done at the same time.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub(crate) fn cover(shot: &mut Bgra) -> Result<usize, String> {
    cover_with(shot, Readings::Together, None)
}

/// How the two readings of a piece are done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readings {
    /// One after the other.
    InTurn,
    /// At the same time, each on a thread of its own.
    Together,
}

/// The parts of a cover and the time each took.
pub(crate) type Parts = Vec<(&'static str, Duration)>;

/// The time of each part of a cover, summed over the pieces.
#[derive(Default)]
struct Spent {
    cut: Duration,
    enlarge: Duration,
    read_1x: Duration,
    read_2x: Duration,
    places: Duration,
    unread: Duration,
    paint: Duration,
    /// What the caller waited for the enlarging and both readings.
    readings: Duration,
}

/// The time now, when times are wanted.
fn clock(timed: bool) -> Option<Instant> {
    timed.then(Instant::now)
}

/// The time since `start`; zero when no time was taken.
fn since(start: Option<Instant>) -> Duration {
    start.map_or(Duration::ZERO, |start| start.elapsed())
}

/// What one reading of a piece answered, and what its enlarging and reading took.
struct Answer {
    read: Result<(Vec<Line>, bool), OcrError>,
    enlarge: Duration,
    reading: Duration,
}

/// Reads `piece`, `times` as large.
fn read_size(piece: &Bgra, times: u32, timed: bool) -> Answer {
    let start = clock(timed);
    let larger = win32::ocr::enlarged(piece, times);
    let enlarge = since(start);
    let start = clock(timed);
    let read = win32::ocr::read(&larger);
    Answer {
        read,
        enlarge,
        reading: since(start),
    }
}

/// Adds what the reading of a piece `left` pixels from the side, `times` as large, found: the
/// words read and the places to cover.
fn gather(
    answer: Answer,
    times: u32,
    (left, width): (u32, u32),
    read: &mut Vec<[i32; 4]>,
    found: &mut Vec<[i32; 4]>,
    spent: &mut Spent,
    timed: bool,
) -> Result<(), String> {
    spent.enlarge = spent.enlarge.saturating_add(answer.enlarge);
    let reading = if times == 1 {
        &mut spent.read_1x
    } else {
        &mut spent.read_2x
    };
    *reading = reading.saturating_add(answer.reading);
    let (lines, more) = answer
        .read
        .map_err(|e| format!("the text of the picture was not read ({e:?})"))?;
    if more {
        return Err("the picture has more lines of text than are read at once".to_owned());
    }
    let start = clock(timed);
    let in_shot = |[l, t, r, b]: [i32; 4]| {
        let (times, left) = (times.cast_signed(), left.cast_signed());
        [
            l / times + left,
            t / times,
            r / times + 1 + left,
            b / times + 1,
        ]
    };
    read.extend(
        lines
            .iter()
            .flat_map(|line| &line.words)
            .map(|w| in_shot(w.place)),
    );
    found.extend(
        places(&lines, width.saturating_mul(times))
            .into_iter()
            .map(in_shot),
    );
    spent.places = spent.places.saturating_add(since(start));
    Ok(())
}

/// [`cover`], with the two readings of each piece done as `readings` says. When `parts` is given,
/// the time of each part of a cover that succeeded is added to it.
#[cfg_attr(
    not(feature = "capture"),
    allow(dead_code, reason = "used by the screen capture")
)]
pub(crate) fn cover_with(
    shot: &mut Bgra,
    readings: Readings,
    parts: Option<&mut Parts>,
) -> Result<usize, String> {
    let timed = parts.is_some();
    let mut spent = Spent::default();
    let mut found: Vec<[i32; 4]> = Vec::new();
    let mut read: Vec<[i32; 4]> = Vec::new();
    let mut left = 0;
    loop {
        let start = clock(timed);
        let piece = cut(shot, left, PIECE);
        spent.cut = spent.cut.saturating_add(since(start));
        let at = (left, piece.width);
        match readings {
            Readings::InTurn => {
                for times in [1, 2] {
                    let start = clock(timed);
                    let answer = read_size(&piece, times, timed);
                    spent.readings = spent.readings.saturating_add(since(start));
                    gather(answer, times, at, &mut read, &mut found, &mut spent, timed)?;
                }
            }
            Readings::Together => {
                let start = clock(timed);
                let answers = std::thread::scope(|scope| {
                    let piece = &piece;
                    [1, 2]
                        .map(|times| (times, scope.spawn(move || read_size(piece, times, timed))))
                        .map(|(times, thread)| (times, thread.join()))
                });
                spent.readings = spent.readings.saturating_add(since(start));
                for (times, answer) in answers {
                    let answer = answer.map_err(|_| {
                        "the text of the picture was not read (the reading thread ended)".to_owned()
                    })?;
                    gather(answer, times, at, &mut read, &mut found, &mut spent, timed)?;
                }
            }
        }
        if left + piece.width >= shot.width {
            break;
        }
        left += PIECE - REPEATED;
    }
    let start = clock(timed);
    found.extend(unread(shot, &read));
    spent.unread = since(start);
    let start = clock(timed);
    // Every datum is found in the text before the first is covered.
    let found = apart(found);
    // The colour beside each is taken before any is painted.
    let papers: Vec<[u8; 3]> = found.iter().map(|p| beside(shot, *p, &found)).collect();
    for (place, paper) in found.iter().zip(papers) {
        paint(shot, *place, paper);
    }
    spent.paint = since(start);
    if let Some(parts) = parts {
        parts.extend([
            ("cut", spent.cut),
            ("enlarge", spent.enlarge),
            ("read_1x", spent.read_1x),
            ("read_2x", spent.read_2x),
            ("places", spent.places),
            ("unread", spent.unread),
            ("paint", spent.paint),
            ("readings", spent.readings),
        ]);
    }
    Ok(found.len())
}

/// The places that look like a long line of text and where Windows read no word. It skips whole lines,
/// a key more than others (measured 2026-12-18, `how_small_text_is_read`), and a model would read them.
///
/// Text is found by its edges: rows of pixels with many changes of light close together, a few of
/// them one under another. A photograph is taller than a line and a border thinner.
fn unread(shot: &Bgra, words: &[[i32; 4]]) -> Vec<[i32; 4]> {
    /// The most pixels between two edges of one line.
    const GAP: usize = 16;
    const SHORTEST: usize = 100;
    const HEIGHTS: std::ops::RangeInclusive<usize> = 5..=48;
    /// A long line in as many of its own heights: about fifteen characters.
    const LONG: usize = 12;
    /// Rows of one line: its left, right, first row and the row after its last.
    type Block = (usize, usize, usize, usize);

    let width = shot.width as usize;
    if width == 0 {
        return Vec::new();
    }
    let mut open: Vec<Block> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    for (y, row) in shot.pixels.chunks_exact(width * 4).enumerate() {
        let light: Vec<i32> = row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| (i32::from(p[0]) + 2 * i32::from(p[1]) + i32::from(p[2])) / 4)
            .collect();
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for x in 1..width {
            if (light[x] - light[x - 1]).abs() < 24 {
                continue;
            }
            match runs.last_mut() {
                Some((_, right, edges)) if x - *right <= GAP => {
                    *right = x;
                    *edges += 1;
                }
                _ => runs.push((x, x, 1)),
            }
        }
        for (left, right, edges) in runs {
            if right - left < SHORTEST || edges * 12 < right - left {
                continue;
            }
            match open
                .iter_mut()
                .find(|b| b.3 >= y && b.0 < right && left < b.1)
            {
                Some(block) => {
                    *block = (block.0.min(left), block.1.max(right), block.2, y + 1);
                }
                None => open.push((left, right, y, y + 1)),
            }
        }
        // A line goes on over one row with no edges.
        let (ended, going): (Vec<Block>, Vec<Block>) =
            open.into_iter().partition(|block| block.3 < y);
        blocks.extend(ended);
        open = going;
    }
    blocks.extend(open);

    let mut found = Vec::new();
    for (left, right, top, bottom) in blocks {
        let height = bottom - top;
        if !HEIGHTS.contains(&height) {
            continue;
        }
        let side = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
        let middle = side(top + height / 2);
        let mut read: Vec<(i32, i32)> = words
            .iter()
            .filter(|word| (word[1]..word[3]).contains(&middle))
            .map(|word| (word[0], word[2]))
            .collect();
        read.sort_unstable();
        read.push((side(right), side(right)));
        let mut from = side(left);
        for (start, end) in read {
            let start = start.min(side(right));
            if start - from >= side(height * LONG) {
                let margin = side(height / 4);
                found.push([from, side(top) - margin, start, side(bottom) + margin]);
            }
            from = from.max(end);
        }
    }
    found
}

/// The columns of `shot` from `left`, at most `width` of them.
fn cut(shot: &Bgra, left: u32, width: u32) -> Bgra {
    let left = left.min(shot.width);
    let width = width.min(shot.width - left);
    let row = shot.width as usize * 4;
    let (from, to) = (left as usize * 4, (left + width) as usize * 4);
    Bgra {
        width,
        height: shot.height,
        pixels: if row == 0 {
            Vec::new()
        } else {
            shot.pixels
                .chunks_exact(row)
                .flat_map(|line| &line[from..to])
                .copied()
                .collect()
        },
    }
}

/// The places with those that meet joined into one.
fn apart(places: Vec<[i32; 4]>) -> Vec<[i32; 4]> {
    let mut apart: Vec<[i32; 4]> = Vec::with_capacity(places.len());
    for mut place in places {
        while let Some(n) = apart.iter().position(|other| {
            place[0] < other[2] && other[0] < place[2] && place[1] < other[3] && other[1] < place[3]
        }) {
            let other = apart.swap_remove(n);
            place = [
                place[0].min(other[0]),
                place[1].min(other[1]),
                place[2].max(other[2]),
                place[3].max(other[3]),
            ];
        }
        apart.push(place);
    }
    apart
}

/// The places to cover in a picture `width` wide, from the lines read in it. Windows gives the name of a
/// field and its value as two lines at times, so the words of one height are put together first.
fn places(lines: &[Line], width: u32) -> Vec<[i32; 4]> {
    let mut found = Vec::new();
    let mut rows = rows(lines);
    rows.sort_by_key(|row| row[0].place[1]);
    for (n, row) in rows.iter().enumerate() {
        let height = height_of(row);
        // Words with a wide space between them are of different columns.
        let mut start = 0;
        for end in 1..=row.len() {
            let far = |gap: i32| gap > height * 3;
            if end == row.len() || far(row[end].place[0] - row[end - 1].place[2]) {
                found.extend(of_shape(&row[start..end]));
                start = end;
            }
        }
        found.extend(after_names(
            row,
            rows.get(n + 1).map(Vec::as_slice),
            height,
            width,
        ));
        found.extend(after_labels(row, &rows[n + 1..], height));
    }
    found
}

fn height_of(row: &[Word]) -> i32 {
    row.iter()
        .map(|word| word.place[3] - word.place[1])
        .max()
        .unwrap_or(0)
        .max(1)
}

/// The words of all the lines, those of one height together, each row from left to right.
fn rows(lines: &[Line]) -> Vec<Vec<Word>> {
    let mut rows: Vec<Vec<Word>> = Vec::new();
    let middle = |word: &Word| i32::midpoint(word.place[1], word.place[3]);
    for word in lines.iter().flat_map(|line| &line.words) {
        match rows.iter_mut().find(|row| {
            let [_, top, _, bottom] = row[0].place;
            (top..bottom).contains(&middle(word))
                && (word.place[1]..word.place[3]).contains(&middle(&row[0]))
        }) {
            Some(row) => row.push(word.clone()),
            None => rows.push(vec![word.clone()]),
        }
    }
    for row in &mut rows {
        row.sort_by_key(|word| word.place[0]);
    }
    rows
}

/// What follows the name of a field of the list, as one place from its first word to its last. When
/// Windows read nothing there, the space where the value would be: it does skip a value at times.
/// The value may stand under its name too, so the text right below it goes with that space.
fn after_names(row: &[Word], below: Option<&[Word]>, height: i32, width: u32) -> Vec<[i32; 4]> {
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let top = row.iter().map(|w| w.place[1]).min().unwrap_or(0);
    let bottom = row.iter().map(|w| w.place[3]).max().unwrap_or(0);
    let mut found = Vec::new();
    for at in 0..row.len() {
        let text = row[at].text.as_str();
        // The sign after the name: at the end of its word, alone in the next one, or inside the word when
        // the value was read joined to it.
        let (name, joined) = match text.split_once([':', '=']) {
            Some((name, value)) => (name, !value.trim().is_empty()),
            None => (text, false),
        };
        let signed = text.contains([':', '=']);
        let Some(first) = names_a_field(row, at, name, height, signed) else {
            continue;
        };
        let from = if joined { at } else { at + 1 };
        let mut end = from;
        while end < row.len() {
            let gap = row[end].place[0] - if end == 0 { 0 } else { row[end - 1].place[2] };
            // The value may stand in a column of its own, so the first space may be wide.
            if end > from && gap > height * 3 || end == from && !joined && gap > height * 40 {
                break;
            }
            // The name of the next field ends this one.
            if let Some((name, _)) = row[end].text.split_once([':', '='])
                && let Some(next) = names_a_field(row, end, name, height, true)
                && next > at
            {
                end = next.max(from);
                break;
            }
            end += 1;
        }
        let value = &row[from.min(end)..end];
        // With no sign after it the name may be of a sentence: a number has to follow.
        let digits = value
            .iter()
            .flat_map(|w| w.text.chars())
            .filter(char::is_ascii_digit)
            .count();
        if !signed && (digits < 4 || value.iter().any(|w| w.text.contains([':', '=']))) {
            continue;
        }
        let place = match (value.first(), value.last()) {
            (Some(first), Some(last)) => [first.place[0], top, last.place[2], bottom],
            _ => {
                let next = row.get(at + 1).map_or(width, |w| w.place[0]);
                let start = row[at].place[2] + height / 2;
                found.extend(below.and_then(|below| under_name(row, first, at, below, height, 2)));
                [
                    start,
                    top,
                    next.min(start.saturating_add(height * 60)).min(width),
                    bottom,
                ]
            }
        };
        if place[0] < place[2] {
            // Its width says how long the datum is: rounded up.
            let step = height * 3;
            let wide = (place[2] - place[0] + step - 1) / step * step;
            let next = row.get(end).map_or(width, |word| word.place[0]);
            let right = place[0].saturating_add(wide).min(next).min(width);
            found.push([place[0], top, right.max(place[2]), bottom]);
        }
    }
    found
}

/// What stands under the label of a field, and for a password beside it too. A form writes the name
/// alone in its place, with no sign after it (BUG-313). Another label is not taken for the value.
fn after_labels(row: &[Word], below: &[Vec<Word>], height: i32) -> Vec<[i32; 4]> {
    let own = parts(row, height);
    let mut found = Vec::new();
    for (n, part) in own.iter().enumerate() {
        let Some(password) = label_of(&row[part.clone()]) else {
            continue;
        };
        // A page leaves more space between the name of a password and its value than a dialog does.
        let lines = if password { 4 } else { 2 };
        // The first text under it: a row between them may be of another column of the page.
        let under = below.iter().find_map(|below| {
            under_name(row, part.start, part.end - 1, below, height, lines)
                .map(|place| (below, place))
        });
        if let Some((below, place)) = under {
            let is_label = parts(below, height).into_iter().any(|part| {
                let words = &below[part];
                words.iter().any(|word| word.place[0] == place[0]) && label_of(words).is_some()
            });
            if !is_label {
                found.push(place);
            }
        }
        if password
            && let Some(next) = own.get(n + 1)
            && row[next.start].place[0] - row[part.end - 1].place[2] <= height * 40
            && label_of(&row[next.clone()]).is_none()
        {
            let value = &row[next.clone()];
            found.push([
                value[0].place[0],
                value.iter().map(|w| w.place[1]).min().unwrap_or(0),
                value[value.len() - 1].place[2],
                value.iter().map(|w| w.place[3]).max().unwrap_or(0),
            ]);
        }
    }
    found
}

/// The words of a row that stand together, as ranges of it.
fn parts(row: &[Word], height: i32) -> Vec<Range<usize>> {
    let mut parts: Vec<Range<usize>> = Vec::new();
    for at in 0..row.len() {
        match parts.last_mut() {
            Some(part) if row[at].place[0] - row[at - 1].place[2] <= height => part.end = at + 1,
            _ => parts.push(at..at + 1),
        }
    }
    parts
}

/// [`label`] of the words of a picture.
fn label_of(words: &[Word]) -> Option<bool> {
    let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    label(&words)
}

/// Whether the words are the name of a field of the list and nothing else but words of [`BEFORE`]:
/// `Some(true)` for a password's, `None` when they are not such a name.
fn label(words: &[&str]) -> Option<bool> {
    // "Forgot your password?" asks; it names no field.
    if words.last().is_some_and(|word| word.ends_with('?')) {
        return None;
    }
    for first in 0..words.len() {
        let name = plain(&words[first..].concat());
        if FIELDS[0].contains(&name) {
            return Some(FIELDS[2].contains(&name));
        }
        if !FIELDS[3].contains(&plain(words[first])) {
            return None;
        }
    }
    None
}

/// The text right under the name of a field, when it is close (at most `lines` heights under it),
/// starts where the name does and is not the name of another field.
fn under_name(
    row: &[Word],
    first: usize,
    at: usize,
    below: &[Word],
    height: i32,
    lines: i32,
) -> Option<[i32; 4]> {
    let (left, right) = (row[first].place[0] - height, row[at].place[2]);
    let from = below
        .iter()
        .position(|word| word.place[2] > left && word.place[0] < right)?;
    if below[from].place[1] - row[at].place[3] > height * lines {
        return None;
    }
    let mut end = from + 1;
    while end < below.len() && below[end].place[0] - below[end - 1].place[2] <= height * 3 {
        end += 1;
    }
    let value = &below[from..end];
    if value.iter().any(|word| word.text.ends_with([':', '='])) {
        return None;
    }
    Some([
        value[0].place[0],
        value.iter().map(|w| w.place[1]).min()?,
        value[value.len() - 1].place[2],
        value.iter().map(|w| w.place[3]).max()?,
    ])
}

/// The first of the words of `row` up to `at` (its own part, `last`) that are the name of a field of the
/// list; `None` when they are not one.
/// `signed` says that a `:` or `=` follows. Windows splits a word and changes a letter at times, so
/// the words are compared joined and with the letters it mixes up made one ([`plain`]).
fn names_a_field(row: &[Word], at: usize, last: &str, height: i32, signed: bool) -> Option<usize> {
    let mut joined = last.to_owned();
    let mut first = at;
    loop {
        let plain_name = plain(&joined);
        let starts = first == 0 || row[first].place[0] - row[first - 1].place[2] > height;
        if !plain_name.is_empty()
            && (FIELDS[0].contains(&plain_name)
                || (signed && starts && FIELDS[1].contains(&plain_name)))
        {
            return Some(first);
        }
        if starts || at - first == 7 {
            return None;
        }
        first -= 1;
        joined.insert_str(0, &row[first].text);
    }
}

/// A text as it is compared: small letters with no accent, space or sign, and the letters and digits
/// Windows takes one for another made the same.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase).map(unaccented) {
        plain.push(match c {
            'i' | '1' | '|' => 'l',
            '0' => 'o',
            '5' => 's',
            c if c.is_alphanumeric() => c,
            _ => continue,
        });
    }
    plain.replace("cl", "d").replace("rn", "m")
}

/// A small letter with no accent.
fn unaccented(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' => 'e',
        'í' | 'ì' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }
}

/// The places of the words of one piece of a row that a datum with a known shape touches.
fn of_shape(words: &[Word]) -> Vec<[i32; 4]> {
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
    words
        .iter()
        .zip(&spans)
        .filter(|(_, span)| {
            data.iter()
                .any(|datum| datum.start < span.end && span.start < datum.end)
        })
        .map(|(word, _)| word.place)
        .collect()
}

/// Replaces a place, with a margin (what Windows says of a word's box cuts a letter's edge at times), by
/// what looks blurred and is not a blur of it: large soft tiles in the colour just outside the place, each
/// a little lighter or darker by where it is. A blur or a scramble of the real pixels can be undone or
/// measured; nothing of what is covered takes part in this.
fn paint(shot: &mut Bgra, place: [i32; 4], paper: [u8; 3]) {
    let [left, top, right, bottom] = with_margin(place);
    let within = |at: i32, side: u32| usize::try_from(at.max(0)).unwrap_or(0).min(side as usize);
    let (x0, x1) = (within(left, shot.width), within(right, shot.width));
    let (y0, y1) = (within(top, shot.height), within(bottom, shot.height));
    let width = shot.width as usize;
    // Three tiles in the height of a line: large and soft, so that the place reads as blurred.
    let tile = ((y1.saturating_sub(y0)).div_ceil(3)).max(4);
    let light = paper.iter().map(|c| u32::from(*c)).sum::<u32>() > 3 * 127;
    let ink: u32 = if light { 24 } else { 232 };
    for y in y0..y1 {
        let Some(pixels) = shot
            .pixels
            .get_mut((y * width + x0) * 4..(y * width + x1) * 4)
        else {
            continue;
        };
        for (x, pixel) in (x0..).zip(pixels.as_chunks_mut::<4>().0) {
            // Sixteenths of ink: all of them near the paper, a few lighter or darker than the rest.
            let part =
                [0, 1, 1, 2, 2, 3, 4, 6][scattered(x0 + (x - x0) / tile, y0 + (y - y0) / tile)];
            let shade = |c: u8| {
                u8::try_from((u32::from(c) * (16 - part) + ink * part) / 16).unwrap_or(u8::MAX)
            };
            *pixel = [shade(paper[0]), shade(paper[1]), shade(paper[2]), 255];
        }
    }
}

fn with_margin([left, top, right, bottom]: [i32; 4]) -> [i32; 4] {
    let margin = (bottom.saturating_sub(top) / 4).max(3);
    [
        left.saturating_sub(margin),
        top.saturating_sub(margin),
        right.saturating_add(margin),
        bottom.saturating_add(margin),
    ]
}

/// The colour most seen just outside a place, where no place covers; grey when there is none. Not one
/// point: it can fall on the edge of a letter.
fn beside(shot: &Bgra, place: [i32; 4], all: &[[i32; 4]]) -> [u8; 3] {
    let [left, top, right, bottom] = with_margin(place);
    let side = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    let (left, right) = (left.max(0), right.min(side(shot.width)));
    let (top, bottom) = (top.max(0), bottom.min(side(shot.height)));
    let near: Vec<[i32; 4]> = all.iter().map(|other| with_margin(*other)).collect();
    let around = (left..right)
        .flat_map(|x| [(x, top - 1), (x, bottom)])
        .chain((top..bottom).flat_map(|y| [(left - 1, y), (right, y)]));
    let mut seen: std::collections::BTreeMap<[u8; 3], usize> = std::collections::BTreeMap::new();
    for (x, y) in around {
        if near
            .iter()
            .any(|[l, t, r, b]| (*l..*r).contains(&x) && (*t..*b).contains(&y))
        {
            continue;
        }
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            continue;
        };
        if x >= shot.width || y >= shot.height {
            continue;
        }
        let at = (y as usize * shot.width as usize + x as usize) * 4;
        if let Some(p) = shot.pixels.get(at..at + 3) {
            *seen.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    seen.into_iter()
        .max_by_key(|(_, times)| *times)
        .map_or([128; 3], |(colour, _)| colour)
}

/// A number under 8 that looks drawn by lot and is always the same for a block.
fn scattered(x: usize, y: usize) -> usize {
    let mut mixed = (x as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    mixed ^= mixed >> 29;
    mixed = mixed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    usize::try_from(mixed >> 61).unwrap_or(0)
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
            // A space is read beside a point too.
            let space = |n: usize| {
                text[n] == ' ' && (n > 0 && text[n - 1] == '.' || text.get(n + 1) == Some(&'.'))
            };
            while start > 0 && (part(text[start - 1]) || space(start - 1)) {
                start -= 1;
            }
            let mut from = at + 1;
            if text.get(from) == Some(&' ') {
                from += 1;
            }
            let mut end = from;
            while end < text.len() && (part(text[end]) || space(end)) {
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
    // Windows breaks a long key in pieces: what follows one and looks drawn by lot is the same key.
    let mut in_key = false;
    for word in text.split(|c| *c == ' ') {
        let end = start + word.len();
        in_key = holds_a_secret(&word.iter().collect::<String>()) || (in_key && by_lot(word));
        if in_key {
            // The name of the credential joined to its value stays.
            let named = word
                .iter()
                .position(|c| matches!(c, ':' | '='))
                .filter(|sign| {
                    let name: String = lower[start..start + sign].iter().collect();
                    SECRET_WORDS.iter().any(|known| name.ends_with(known))
                });
            found.push(named.map_or(start, |sign| start + sign + 1)..end);
        }
        start = end + 1;
    }
    found
}

/// Whether a word is a piece of a key and not one of a sentence: five characters or more that mix digits
/// and letters, or have a capital after a small letter.
fn by_lot(word: &[char]) -> bool {
    word.len() >= 5
        && (word.iter().any(char::is_ascii_digit) && word.iter().any(char::is_ascii_alphabetic)
            || word
                .windows(2)
                .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase()))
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
        // A word of nothing but digits and letters taken for one is a number whatever its share.
        let number = digits > letters
            || word.len() > 2
                && word
                    .iter()
                    .all(|c| c.is_ascii_digit() || "OoIlSB".contains(*c));
        for (n, c) in word.iter().enumerate() {
            let digit = match c {
                c if c.is_ascii_digit() => Some(*c),
                'O' | 'o' if number => Some('0'),
                'l' | 'I' if number => Some('1'),
                'S' if number => Some('5'),
                'B' if number => Some('8'),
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
        ["sk", "_test_"].concat(),
        ["sk", "_live_"].concat(),
        ["rk", "_live_"].concat(),
        ["glp", "at-"].concat(),
        ["github", "_pat_"].concat(),
        ["np", "m_"].concat(),
        ["AI", "za"].concat(),
        ["AS", "IA"].concat(),
        ["AB", "SK"].concat(),
        ["SG", "."].concat(),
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

/// The personal data and secrets of one operation, each with the name a model gets for it
/// (`[PASSWORD_1]`). The data stays here: no record, log or message holds this table (BUG-259).
#[cfg(feature = "server")]
#[derive(Default)]
pub(crate) struct Names {
    /// The name and the datum it stands for.
    given: Vec<(String, String)>,
}

#[cfg(feature = "server")]
impl Names {
    /// What of a report is an id or a word of a fixed list: never screen content. A reason is not among
    /// them: it may repeat what it was given (Codex).
    const OF_MOTUS: &[&str] = &[
        "status", "code", "kind", "actions", "cell", "reader", "process", "program", "state",
        "space", "method", "path",
    ];

    /// Gives every sensitive datum in the texts of `report` its name.
    pub(crate) fn hide(&mut self, report: &mut serde_json::Value) {
        use serde_json::Value;
        match report {
            Value::String(text) => *text = self.hide_text(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.hide(item)),
            Value::Object(fields) => {
                // A control says its own name beside what it holds.
                let field = fields
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| is_a_field(name))
                    .map(str::to_owned);
                for (key, value) in fields.iter_mut() {
                    if Self::OF_MOTUS.contains(&key.as_str()) || key.ends_with("id") {
                        continue;
                    }
                    match (key.as_str(), &mut *value, &field) {
                        ("selector", Value::String(selector), _) => {
                            *selector = self.hide_selector(selector);
                        }
                        ("value" | "text", Value::String(held), Some(field)) => {
                            *held = self.name_of(held, field);
                        }
                        _ => self.hide(value),
                    }
                }
            }
            _ => {}
        }
    }

    /// Puts the data back in what a model gives to a tool of this computer: it got names for it. What goes
    /// on to a model or into the answer keeps the names.
    pub(crate) fn restore(&self, arguments: &mut serde_json::Value) {
        const TO_A_MODEL: &[&str] = &[
            "question", "items", "summary", "answer", "reason", "not_done",
        ];
        use serde_json::Value;
        match arguments {
            Value::String(text) => {
                for (name, datum) in &self.given {
                    if text.contains(name.as_str()) {
                        *text = text.replace(name.as_str(), datum);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.restore(item)),
            Value::Object(fields) => fields
                .iter_mut()
                .filter(|(key, _)| !TO_A_MODEL.contains(&key.as_str()))
                .for_each(|(_, value)| self.restore(value)),
            _ => {}
        }
    }

    /// Only the name of the element inside a selector is screen content.
    fn hide_selector(&mut self, selector: &str) -> String {
        let Some((kind, rest)) = selector.split_once("NAME:") else {
            return self.hide_text(selector);
        };
        let name = rest.strip_suffix(']').unwrap_or(rest);
        let name = match name.rsplit_once("; N:") {
            Some((name, n)) if n.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => name,
        };
        let end = &rest[name.len()..];
        format!("{kind}NAME:{}{end}", self.hide_text(name))
    }

    /// The text with the name of each datum in its place: what follows the name of a field, on its line
    /// or under it, and what has a known shape.
    pub(crate) fn hide_text(&mut self, text: &str) -> String {
        // A datum already named is known wherever it stands again; a short one could be part of a word.
        let mut known = text.to_owned();
        for (name, datum) in &self.given {
            if datum.chars().count() >= 5 {
                known = known.replace(datum.as_str(), name);
            }
        }
        let text = known.as_str();
        // As it would stand on a screen: a character eight wide, a line sixteen high.
        const WIDE: usize = 8;
        const LINE: usize = 16;
        const HIGH: usize = 12;
        let side = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
        let lines: Vec<Vec<char>> = text
            .split('\n')
            .map(|line| line.chars().collect())
            .collect();
        let mut rows: Vec<Vec<Word>> = Vec::with_capacity(lines.len());
        let mut spans: Vec<Vec<Range<usize>>> = Vec::with_capacity(lines.len());
        for (n, line) in lines.iter().enumerate() {
            let (mut row, mut of_row) = (Vec::new(), Vec::new());
            // A tab is a column of its own.
            let (mut column, mut at) = (0, 0);
            for piece in line.split_inclusive(|c| c.is_whitespace()) {
                let word: String = piece.iter().filter(|c| !c.is_whitespace()).collect();
                let long = word.chars().count();
                if long > 0 {
                    row.push(Word {
                        text: word,
                        place: [
                            side(column * WIDE),
                            side(n * LINE),
                            side((column + long) * WIDE),
                            side(n * LINE + HIGH),
                        ],
                    });
                    of_row.push(at..at + long);
                }
                at += piece.len();
                column += long
                    + match piece.last() {
                        Some('\t') => 4,
                        Some(c) if c.is_whitespace() => 1,
                        _ => 0,
                    };
            }
            rows.push(row);
            spans.push(of_row);
        }
        // For each line, what is hidden and the field it is of.
        let mut hidden: Vec<Vec<(Range<usize>, String)>> = vec![Vec::new(); lines.len()];
        for (n, row) in rows.iter().enumerate() {
            let below = rows.get(n + 1).filter(|row| !row.is_empty());
            let found = after_names(row, below.map(Vec::as_slice), side(HIGH), u32::MAX);
            for place in found {
                let line = if place[1] == side(n * LINE) { n } else { n + 1 };
                let under = |w: &Word| w.place[0] < place[2] && place[0] < w.place[2];
                let Some(first) = rows[line].iter().position(under) else {
                    continue;
                };
                let last = rows[line].iter().rposition(under).unwrap_or(first);
                let mut from = spans[line][first].start;
                // The value joined to the sign after the name.
                let start = &rows[line][first].text;
                if line == n
                    && let Some((name, _)) = start.split_once([':', '='])
                    && names_a_field(row, first, name, side(HIGH), true).is_some()
                {
                    from += name.chars().count() + 1;
                }
                let field: String = if line == n {
                    let before: String = lines[n][..from].iter().collect();
                    let before = before.trim_end_matches([' ', '\t', ':', '=', '"', '\'']);
                    before
                        .rsplit(['\t', ':', '=', ','])
                        .next()
                        .and_then(|rest| rest.rsplit("  ").next())
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    row.iter()
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                hidden[line].push((from..spans[line][last].end, field));
            }
        }
        for (n, line) in lines.iter().enumerate() {
            for (found, kind) in [
                (emails(line), "email"),
                (numbers(line), "number"),
                (credentials(line), "secret"),
            ] {
                hidden[n].extend(found.into_iter().map(|range| (range, kind.to_owned())));
            }
        }
        let told: Vec<String> = lines
            .iter()
            .zip(hidden)
            .map(|(line, hidden)| self.named(line, hidden))
            .collect();
        told.join("\n")
    }

    /// What a person wrote for the model, with names for its data. A sentence goes on after a datum, so
    /// less is taken than in a window: what is in quotes, or up to a comma or a word that joins; a line
    /// that begins with the name of a field and a sign is all of it.
    pub(crate) fn hide_request(&mut self, text: &str) -> String {
        const JOINS: &[&str] = &[
            "and", "then", "in", "into", "on", "to", "with", "for", "y", "e", "o", "or", "luego",
            "en", "a", "con", "para", "em", "no", "na", "com", "depois",
        ];
        // Between the name of a field and its datum in a sentence: "the card number is 5500".
        const LINKS: &[&str] = &[
            "is", "number", "no", "of", "es", "número", "numero", "de", "é", "será", "my", "mi",
            "meu",
        ];
        let told: Vec<String> = text
            .split('\n')
            .map(|line| {
                let line: Vec<char> = line.chars().collect();
                let mut words: Vec<Range<usize>> = Vec::new();
                for (at, c) in line.iter().enumerate() {
                    match words.last_mut() {
                        _ if c.is_whitespace() => {}
                        Some(word) if word.end == at => word.end = at + 1,
                        _ => words.push(at..at + 1),
                    }
                }
                let said = |range: &Range<usize>| line[range.clone()].iter().collect::<String>();
                let mut hidden: Vec<(Range<usize>, String)> = Vec::new();
                for at in 0..words.len() {
                    let sign = line[words[at].clone()]
                        .iter()
                        .position(|c| matches!(c, ':' | '='))
                        .map(|sign| words[at].start + sign);
                    let name_end = sign.unwrap_or(words[at].end);
                    let Some((first, field)) = (at.saturating_sub(7)..=at).find_map(|first| {
                        let name = said(&(words[first].start..name_end));
                        let begins =
                            first == 0 || line[words[first - 1].end - 1].is_ascii_punctuation();
                        let plain = plain(&name);
                        let known = FIELDS[0].contains(&plain)
                            || (sign.is_some() && begins && FIELDS[1].contains(&plain));
                        (!plain.is_empty() && known).then_some((first, name))
                    }) else {
                        continue;
                    };
                    let after = sign.map_or(name_end, |sign| sign + 1);
                    let Some(mut start) = (after..line.len()).find(|n| !line[*n].is_whitespace())
                    else {
                        continue;
                    };
                    let closes = match line[start] {
                        '"' => Some('"'),
                        '\'' => Some('\''),
                        '`' => Some('`'),
                        '\u{201c}' => Some('\u{201d}'),
                        '\u{ab}' => Some('\u{bb}'),
                        _ => None,
                    };
                    if let Some(closes) = closes {
                        let end = (start + 1..line.len())
                            .find(|n| line[*n] == closes)
                            .unwrap_or(line.len());
                        hidden.push((start + 1..end, field));
                        continue;
                    }
                    let whole_line = sign.is_some() && first == 0;
                    let mut end = start;
                    for word in words.iter().filter(|word| word.end > start) {
                        let text = said(&(word.start.max(start)..word.end));
                        let joins = JOINS.contains(&text.to_lowercase().as_str());
                        if end > start && joins && !whole_line {
                            break;
                        }
                        end = word.end;
                        if !whole_line && text.ends_with([',', ';', '.']) {
                            end -= 1;
                            break;
                        }
                    }
                    // "the password is horse" says which word is the datum.
                    let mut told_is = false;
                    if sign.is_none() {
                        let mut datum = None;
                        for word in words.iter().filter(|word| word.start >= start) {
                            let text = said(word).to_lowercase();
                            if !LINKS.contains(&text.as_str()) {
                                datum = Some(word.start);
                                told_is &= !JOINS.contains(&text.as_str());
                                break;
                            }
                            told_is |= matches!(text.as_str(), "is" | "es" | "é");
                        }
                        let Some(datum) = datum.filter(|datum| *datum < end) else {
                            continue;
                        };
                        start = datum;
                    }
                    // A number or an address by its shape ends where the shape ends.
                    let shape = numbers(&line[start..end])
                        .into_iter()
                        .chain(emails(&line[start..end]))
                        .find(|shape| sign.is_none() || shape.start == 0);
                    if let Some(shape) = shape {
                        hidden.push((start + shape.start..start + shape.end, field));
                        continue;
                    }
                    let value = &line[start..end];
                    let digits = value.iter().filter(|c| c.is_ascii_digit()).count();
                    let first_word = value
                        .split(|c| c.is_whitespace())
                        .next()
                        .unwrap_or_default();
                    if sign.is_some() || told_is || digits >= 4 || by_lot(first_word) {
                        hidden.push((start..end, field));
                    }
                }
                for (found, kind) in [(emails(&line), "email"), (numbers(&line), "number")] {
                    hidden.extend(found.into_iter().map(|range| (range, kind.to_owned())));
                }
                for word in &words {
                    let text = said(word);
                    // A value joined to its name was taken above.
                    if holds_a_secret(&text) && !text.contains([':', '=']) {
                        hidden.push((word.clone(), "secret".to_owned()));
                    }
                }
                self.named(&line, hidden)
            })
            .collect();
        told.join("\n")
    }

    /// `line` with a name in each of the places `hidden`, each with the field it is of.
    fn named(&mut self, line: &[char], mut hidden: Vec<(Range<usize>, String)>) -> String {
        hidden.retain(|(range, _)| range.start < range.end);
        // The name of a field comes first among those that begin together.
        hidden.sort_by_key(|(range, _)| range.start);
        let mut told = String::new();
        let (mut at, mut n) = (0, 0);
        while n < hidden.len() {
            let (Range { start, mut end }, field) = hidden[n].clone();
            n += 1;
            while n < hidden.len() && hidden[n].0.start < end {
                end = end.max(hidden[n].0.end);
                n += 1;
            }
            told.extend(&line[at..start]);
            let datum: String = line[start..end].iter().collect();
            let value = datum.trim();
            let lead = datum.len() - datum.trim_start().len();
            told.push_str(&datum[..lead]);
            told.push_str(&self.name_of(value, &field));
            told.push_str(&datum[lead + value.len()..]);
            at = end;
        }
        told.extend(&line[at..]);
        told
    }

    /// The name of `datum`: the one it has already, or a new one after its field.
    fn name_of(&mut self, datum: &str, field: &str) -> String {
        if !datum.chars().any(char::is_alphanumeric)
            || says_it_is_empty(datum)
            || says_it_is_covered(datum)
            || self.given.iter().any(|(name, _)| name == datum)
        {
            return datum.to_owned();
        }
        if let Some((name, _)) = self.given.iter().find(|(_, held)| held == datum) {
            return name.clone();
        }
        let mut kind = String::new();
        // A leading line number is not part of the field name.
        let field = field.trim_start_matches(|c: char| !c.is_alphabetic());
        for c in field.chars().flat_map(char::to_lowercase).map(unaccented) {
            if c.is_ascii_alphanumeric() {
                kind.push(c.to_ascii_uppercase());
            } else if !kind.is_empty() && !kind.ends_with('_') {
                kind.push('_');
            }
        }
        let kind: String = kind.chars().take(24).collect();
        let kind = match kind.trim_matches('_') {
            "" => "DATUM",
            kind => kind,
        };
        let begins = format!("[{kind}_");
        let count = self
            .given
            .iter()
            .filter(|(name, _)| {
                name.strip_prefix(&begins)
                    .and_then(|rest| rest.strip_suffix(']'))
                    .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
            .count();
        let name = format!("{begins}{}]", count + 1);
        self.given.push((name.clone(), datum.to_owned()));
        name
    }
}

/// Whether what stands after the name of a field says it is empty (BUG-262).
#[cfg(feature = "server")]
fn says_it_is_empty(text: &str) -> bool {
    const NOTHING: &[&str] = &[
        "empty",
        "blank",
        "none",
        "nothing",
        "null",
        "missing",
        "no value",
        "not filled",
        "n/a",
        "vacio",
        "vacia",
        "en blanco",
        "ninguno",
        "nada",
        "sin valor",
        "vazio",
        "vazia",
        "em branco",
        "nenhum",
        "sem valor",
    ];
    let said: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .map(unaccented)
        .collect();
    let said = said.trim_matches(|c: char| !c.is_alphanumeric());
    let said = ["is ", "it is ", "esta ", "es "]
        .iter()
        .find_map(|begins| said.strip_prefix(begins))
        .unwrap_or(said);
    NOTHING.contains(&said)
}

/// Whether what stands after a field name is a placeholder for a hidden value (BUG-267).
#[cfg(feature = "server")]
fn says_it_is_covered(text: &str) -> bool {
    const COVERED: &[&str] = &[
        "covered",
        "hidden",
        "masked",
        "oculto",
        "oculta",
        "tapado",
        "tapada",
        "coberto",
        "coberta",
        "mascarado",
        "mascarada",
    ];
    let said: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .map(unaccented)
        .collect();
    let said = said.trim_matches(|c: char| !c.is_alphanumeric());
    let said = ["is ", "it is ", "esta ", "es "]
        .iter()
        .find_map(|begins| said.strip_prefix(begins))
        .unwrap_or(said);
    COVERED.contains(&said)
}

/// Whether a control's whole name is the name of a field that holds personal data or a secret.
#[cfg(feature = "server")]
fn is_a_field(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    label(&words).is_some() || FIELDS[1].contains(&plain(name))
}

/// The lists as [`plain`] writes them: [`ANYWHERE`] with every name of a password, [`WHOLE`], the names
/// of a password alone ([`PASSWORDS`], each also with [`AFTER`]), and [`BEFORE`].
static FIELDS: std::sync::LazyLock<[std::collections::HashSet<String>; 4]> =
    std::sync::LazyLock::new(|| {
        let [mut anywhere, whole, before] = [ANYWHERE, WHOLE, BEFORE].map(|list| {
            list.iter()
                .map(|name| plain(name))
                .collect::<std::collections::HashSet<_>>()
        });
        let mut passwords = std::collections::HashSet::new();
        for name in PASSWORDS {
            passwords.insert(plain(name));
            passwords.extend(AFTER.iter().map(|after| plain(&format!("{name} {after}"))));
        }
        anywhere.extend(passwords.iter().cloned());
        [anywhere, whole, passwords, before]
    });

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

    #[cfg(feature = "server")]
    #[test]
    fn a_text_is_told_with_the_names_of_its_data() {
        let mut names = Names::default();
        let form = "Name:        Ana Example\nE-mail:      ana@example.com\nCard:\t4111 1111 1111 1111\nSenha:    hunter two\nCity:        Sample Town\nOrder:       2026-12-18, 3 items\r\nContraseña=abc\nSenha:\n  other one\n";
        let told = names.hide_text(form);
        let wanted = "Name:        [NAME_1]\nE-mail:      [E_MAIL_1]\nCard:\t[CARD_1]\nSenha:    [SENHA_1]\nCity:        Sample Town\nOrder:       2026-12-18, 3 items\r\nContraseña=[CONTRASENA_1]\nSenha:\n  [SENHA_2]\n";
        assert_eq!(told, wanted);
        assert_eq!(names.hide_text("4. CPF: 202.795.488-00"), "4. CPF: [CPF_1]");
        // The same datum keeps its name, and a text already told stays as it is.
        assert_eq!(names.hide_text("to ana@example.com"), "to [E_MAIL_1]");
        assert_eq!(names.hide_text(&told), told);
        assert_eq!(
            names.hide_text("no field holds hunter two"),
            "no field holds [SENHA_1]"
        );
        let mut refused =
            serde_json::json!({ "code": "not_found", "detail": "no hunter two here" });
        names.hide(&mut refused);
        assert_eq!(refused["detail"], "no [SENHA_1] here");
        for plain in [
            "",
            "\n",
            "Save",
            "File name: notes.txt",
            ":",
            "12",
            "4. CPF: (empty)\n5. Telefone: vazio",
            "Senha: is blank.",
        ] {
            assert_eq!(names.hide_text(plain), plain);
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_request_is_told_by_names_and_its_instructions_stay() {
        for (asked, told) in [
            (
                "Type the card 4111 1111 1111 1111 into the form and press Send",
                "Type the card [CARD_1] into the form and press Send",
            ),
            (
                "Sign in with user: ana, senha: \"abc def\" and press Enter",
                "Sign in with user: ana, senha: \"[SENHA_1]\" and press Enter",
            ),
            (
                "use the senha Hunter22 and go on",
                "use the senha [SENHA_1] and go on",
            ),
            (
                "the card number is 5500 0000 0000 0004, the city is Curitiba",
                "the card number is [CARD_1], the city is Curitiba",
            ),
            ("the password is Hunter22", "the password is [PASSWORD_1]"),
            ("the card number is", "the card number is"),
            (
                "the password is correcthorse, then press Enter",
                "the password is [PASSWORD_1], then press Enter",
            ),
            (
                "use the password Hunter22 and go on",
                "use the password [PASSWORD_1] and go on",
            ),
            (
                "the password is in the other window",
                "the password is in the other window",
            ),
            (
                "card: 4111 1111 1111 1111, send it",
                "card: [CARD_1], send it",
            ),
            ("Name: Ana Example de la Cruz", "Name: [NAME_1]"),
            (
                "write to ana@example.com, then stop",
                "write to [EMAIL_1], then stop",
            ),
            (
                "Press the Card button and read the Phone label",
                "Press the Card button and read the Phone label",
            ),
            ("", ""),
            ("senha:", "senha:"),
            ("senha: \"", "senha: \""),
        ] {
            assert_eq!(Names::default().hide_request(asked), told);
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_covered_value_is_not_given_a_datum_name() {
        let mut names = Names::default();
        for text in [
            "Name: [COVERED]",
            "CPF: [HIDDEN]",
            "Senha: [OCULTO]",
            "Telefone: [TAPADO]",
            "Correo: [COBERTO]",
            "Name: is covered.",
            "Valor: está oculto.",
        ] {
            assert_eq!(names.hide_text(text), text, "{text}");
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_control_is_told_by_names_and_its_selector_comes_back() {
        let mut names = Names::default();
        let real = "[ELEMENT:list_item; NAME:ana@example.com; N:2]";
        let mut report = serde_json::json!({ "status": "completed", "window_id": 7, "elements": [
            { "kind": "edit", "name": "Password", "value": "hunter2", "selector": "[ELEMENT:edit; NAME:Password]" },
            { "kind": "list_item", "name": "ana@example.com", "selector": real },
            { "kind": "button", "name": "Save", "selector": "[ELEMENT:button; NAME:Save]" },
        ] });
        names.hide(&mut report);
        assert_eq!(report["elements"][0]["value"], "[PASSWORD_1]");
        assert_eq!(
            report["elements"][0]["selector"],
            "[ELEMENT:edit; NAME:Password]"
        );
        assert_eq!(
            report["elements"][2]["selector"],
            "[ELEMENT:button; NAME:Save]"
        );
        let told = &report["elements"][1]["selector"];
        assert_eq!(told, "[ELEMENT:list_item; NAME:[EMAIL_1]; N:2]");
        let mut call = serde_json::json!({ "window_id": 7, "selector": told, "text": "[EMAIL_1]" });
        names.restore(&mut call);
        assert_eq!(call["selector"], real);
        assert_eq!(call["text"], "ana@example.com");
        let mut asked = serde_json::json!({ "question": "is [EMAIL_1] there?" });
        names.restore(&mut asked);
        assert_eq!(asked["question"], "is [EMAIL_1] there?");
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

    /// A word as Windows gives it, 7 pixels a letter and 12 high.
    fn at(text: &str, left: i32, top: i32) -> Word {
        let wide = i32::try_from(text.chars().count()).unwrap() * 7;
        Word {
            text: text.to_owned(),
            place: [left, top, left + wide, top + 12],
        }
    }

    /// Each piece of text as a line of its own, the way Windows gives the columns of a form.
    fn lines(pieces: &[(&str, i32, i32)]) -> Vec<Line> {
        pieces
            .iter()
            .map(|(text, left, top)| {
                let mut next = *left;
                let words: Vec<Word> = text
                    .split(' ')
                    .map(|part| {
                        let word = at(part, next, *top);
                        next = word.place[2] + 7;
                        word
                    })
                    .collect();
                Line {
                    text: (*text).to_owned(),
                    place: [*left, *top, next, *top + 12],
                    words,
                }
            })
            .collect()
    }

    /// Whether the whole of a word is under one of the places.
    fn under(places: &[[i32; 4]], word: &Word) -> bool {
        let [l, t, r, b] = word.place;
        places
            .iter()
            .any(|p| p[0] <= l && p[1] <= t && p[2] >= r && p[3] >= b)
    }

    /// What Windows read of small text on 2026-12-18 (`how_small_text_is_read`): the value wrong, the name
    /// split or with a letter changed. The value is covered all the same.
    #[test]
    fn what_follows_the_name_of_a_field_is_covered_however_it_was_read() {
        for (name, value) in [
            ("Name:", "Ana Example"),
            ("E-mail :", "ana. examp14examp1e. com"),
            ("CPF:", "529.982247-25"),
            ("CPF:", "529.982.247 25"),
            ("Ca rd :", "5500 eeee"),
            ("Carcl:", "55(X) (xxx) (xxx)"),
            ("Phone:", "(11) 91B4-5678"),
            ("P assword :", "op en -sesame"),
            ("Passworcl:", "open-sesame"),
            ("Passport", "ABI 23456"),
            ("Your passport number:", "AB123456"),
            ("Contraseña:", "dos palabras"),
            ("Endereço:", "Rua Exemplo 10"),
            ("Data de nascimento:", "01/02/1990"),
        ] {
            let read = lines(&[(name, 10, 100), (value, 180, 101)]);
            let found = places(&read, 800);
            for word in &read[1].words {
                assert!(under(&found, word), "{name} {value}: {found:?}");
            }
            for word in &read[0].words {
                assert!(!under(&found, word), "{name} itself: {found:?}");
            }
        }
    }

    #[test]
    fn a_value_windows_did_not_read_is_covered_by_its_space() {
        let found = places(&lines(&[("Card:", 10, 100)]), 800);
        assert_eq!(found.len(), 1);
        assert!(found[0][0] < 60 && found[0][2] > 300, "{found:?}");
        // At the edge of the picture there is no such space.
        assert!(places(&lines(&[("Card:", 10, 100)]), 45).is_empty());
        assert!(places(&[], 800).is_empty());
    }

    #[test]
    fn names_that_are_not_of_personal_data_cover_nothing() {
        for text in [
            "File name: report",
            "Order: 3 items",
            "City: Sample Town",
            "the card was sent",
            "Name Size Type",
            ":",
            "= 59",
        ] {
            assert!(places(&lines(&[(text, 10, 100)]), 800).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_value_under_its_name_is_covered_and_the_next_name_is_not() {
        let read = lines(&[("Password:", 10, 100), ("open sesame", 10, 118)]);
        let found = places(&read, 800);
        assert!(read[1].words.iter().all(|w| under(&found, w)), "{found:?}");
        // A list of names with their values beside them, not read: no name is covered.
        let read = lines(&[
            ("CPF:", 10, 100),
            ("Card:", 10, 118),
            ("Town square", 10, 180),
        ]);
        let found = places(&read, 800);
        assert!(!under(&found, &read[1].words[0]), "{found:?}");
        assert!(!under(&found, &read[2].words[0]), "{found:?}");
        // Two fields on one row: each value, and not the name between them.
        let read = lines(&[("CPF: 529 Phone: 555-0100", 10, 100)]);
        let found = places(&read, 800);
        let words = &read[0].words;
        assert!(
            under(&found, &words[1]) && under(&found, &words[3]),
            "{found:?}"
        );
        assert!(!under(&found, &words[2]), "{found:?}");
    }

    /// BUG-313: a web form writes "Contraseña actual" alone, with the value under it or beside it. The
    /// value is made of plain words, so only its label says what it is.
    #[test]
    fn a_password_in_clear_is_covered_under_its_label_however_it_is_worded() {
        for name in [
            "Password",
            "Current password",
            "Confirm your new password",
            "Password again",
            "Contraseña actual",
            "Nueva contraseña *",
            "Confirma tu nueva contraseña",
            "Senha atual",
            "Repita a nova senha",
            "PIN actual",
        ] {
            // Under it, close and as far as a page puts it, and in a column beside it.
            for (left, top) in [(10, 124), (10, 160), (300, 101)] {
                let read = lines(&[(name, 10, 100), ("hunter two", left, top)]);
                let found = places(&read, 800);
                assert!(
                    read[1].words.iter().all(|w| under(&found, w)),
                    "{name} at {left},{top}: {found:?}"
                );
                assert!(
                    !read[0].words.iter().any(|w| under(&found, w)),
                    "{name} itself: {found:?}"
                );
            }
            let signed = format!("{name}:");
            let read = lines(&[(signed.as_str(), 10, 100), ("hunter two", 300, 101)]);
            let found = places(&read, 800);
            assert!(
                read[1].words.iter().all(|w| under(&found, w)),
                "{signed} {found:?}"
            );
        }
        // A row of another column of the page comes between the name and the value.
        let read = lines(&[
            ("Contraseña actual", 10, 100),
            ("Inicio", 500, 116),
            ("hunter two", 10, 134),
        ]);
        let found = places(&read, 800);
        assert!(read[2].words.iter().all(|w| under(&found, w)), "{found:?}");
        assert!(!under(&found, &read[1].words[0]), "{found:?}");
    }

    #[test]
    fn a_label_covers_its_value_and_nothing_else() {
        for (above, below) in [
            ("Show password", "Sign in"),
            ("Forgot your password?", "Sign in"),
            ("Change password policy", "Sign in"),
            // An empty field: what comes under its name is the name of the next one.
            ("Contraseña actual", "Nueva contraseña"),
        ] {
            let read = lines(&[(above, 10, 100), (below, 10, 120)]);
            let found = places(&read, 800);
            assert!(found.is_empty(), "{above} / {below}: {found:?}");
        }
        // One pixel past the space a page leaves (4 heights), and at it.
        let read = |top| lines(&[("Password", 10, 100), ("hunter two", 10, top)]);
        assert!(!places(&read(112 + 48), 800).is_empty());
        assert!(places(&read(112 + 49), 800).is_empty());
        // Two fields side by side: each value, no name.
        let read = lines(&[
            ("Contraseña actual", 10, 100),
            ("Nueva contraseña", 300, 100),
            ("hunter two", 10, 130),
            ("other three", 300, 130),
        ]);
        let found = places(&read, 800);
        for (line, covered) in read.iter().zip([false, false, true, true]) {
            for word in &line.words {
                assert_eq!(under(&found, word), covered, "{}: {found:?}", word.text);
            }
        }
        // A table: the cell under the name, not the next column.
        let read = lines(&[
            ("Usuario", 10, 100),
            ("Rol", 200, 100),
            ("ana", 10, 118),
            ("editor", 200, 118),
        ]);
        let found = places(&read, 800);
        assert!(under(&found, &read[2].words[0]), "{found:?}");
        assert!(!under(&found, &read[3].words[0]), "{found:?}");
        assert!(!under(&found, &read[1].words[0]), "{found:?}");
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_control_named_as_a_password_does_not_give_its_value() {
        for name in [
            "Contraseña actual",
            "Nueva contraseña",
            "Current password *",
            "Senha atual",
        ] {
            let mut report = serde_json::json!({ "elements": [
                { "kind": "edit", "name": name, "value": "hunter two" } ] });
            Names::default().hide(&mut report);
            let told = report["elements"][0]["value"].as_str().unwrap();
            assert!(
                told.starts_with('[') && !told.contains("hunter"),
                "{name}: {told}"
            );
        }
        let mut report = serde_json::json!({ "elements": [
            { "kind": "check_box", "name": "Show password", "value": "on" } ] });
        Names::default().hide(&mut report);
        assert_eq!(report["elements"][0]["value"], "on");
    }

    #[test]
    fn a_long_line_windows_did_not_read_is_covered_and_one_it_read_is_not() {
        // Strokes two pixels wide every four, as text is; ten rows high.
        let mut shot = Bgra {
            width: 400,
            height: 120,
            pixels: vec![40; 400 * 120 * 4],
        };
        let mut strokes = |xs: Range<usize>, ys: Range<usize>| {
            for y in ys {
                for x in xs.clone().filter(|x| x % 4 < 2) {
                    shot.pixels[(y * 400 + x) * 4..(y * 400 + x) * 4 + 3].fill(220);
                }
            }
        };
        strokes(20..300, 10..20); // read
        strokes(20..300, 30..40); // not read
        strokes(20..90, 50..60); // not read, and short
        strokes(20..300, 65..67); // a border
        strokes(20..300, 70..80); // only its beginning was read
        let words = [[18, 9, 302, 21], [18, 69, 100, 81]];
        let found = unread(&shot, &words);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0][0] <= 21 && found[0][2] >= 297, "{found:?}");
        assert!(found[0][1] <= 30 && found[0][3] >= 40, "{found:?}");
        assert!(found[1][0] <= 100 && found[1][2] >= 297, "{found:?}");
        // A photograph is no line of text.
        for (n, byte) in shot.pixels.iter_mut().enumerate() {
            *byte = if n / 4 % 4 < 2 { 220 } else { 40 };
        }
        assert_eq!(unread(&shot, &[]), Vec::<[i32; 4]>::new());
    }

    #[test]
    fn a_key_read_in_pieces_is_covered_whole() {
        let key = ["sk", "-ant-api03-"].concat();
        let read = format!("{key} kKoAnZQbNN IVQPaSF and more text");
        let hidden = masked(&read);
        assert!(
            !hidden.contains("kKoAn") && !hidden.contains("VQPaSF"),
            "{hidden}"
        );
        assert!(hidden.ends_with("and more text"), "{hidden}");
    }

    #[test]
    fn the_pattern_does_not_depend_on_what_it_covers() {
        let covered = |fill: u8| {
            let mut shot = Bgra {
                width: 100,
                height: 30,
                pixels: vec![200; 100 * 30 * 4],
            };
            for y in 10..20 {
                shot.pixels[(y * 100 + 40) * 4..(y * 100 + 80) * 4].fill(fill);
            }
            let paper = beside(&shot, [40, 10, 80, 20], &[[40, 10, 80, 20]]);
            paint(&mut shot, [40, 10, 80, 20], paper);
            shot
        };
        let (one, other) = (covered(0), covered(255));
        assert!(one.pixels == other.pixels);
        let at = |x: usize, y: usize| one.pixels[(y * 100 + x) * 4];
        assert_eq!((at(36, 15), at(60, 6), at(60, 23)), (200, 200, 200));
        // Inside it there are blocks of several shades.
        let mut shades: Vec<u8> = (37..83).map(|x| at(x, 15)).collect();
        shades.sort_unstable();
        shades.dedup();
        assert!(shades.len() > 3, "{shades:?}");
        // Past every edge of the picture, where nothing is outside: the same whatever was there.
        let whole = |fill: u8| {
            let mut shot = Bgra {
                width: 100,
                height: 30,
                pixels: vec![fill; 100 * 30 * 4],
            };
            let everything = [-50, -50, 5000, 5000];
            let paper = beside(&shot, everything, &[everything]);
            paint(&mut shot, everything, paper);
            shot.pixels
        };
        assert!(whole(0) == whole(255));
        // The colour beside one is never taken from under another.
        let shot = Bgra {
            width: 100,
            height: 60,
            pixels: (0..60 * 100 * 4)
                .map(|n| if n < 22 * 400 { 10 } else { 90 })
                .collect(),
        };
        let (one, under_it) = ([0, 10, 100, 20], [0, 24, 100, 34]);
        assert_eq!(beside(&shot, under_it, &[one, under_it]), [90; 3]);
    }

    #[test]
    fn a_wide_picture_is_cut_in_pieces_that_overlap() {
        let shot = Bgra {
            width: 5,
            height: 2,
            pixels: (0..40).collect(),
        };
        let piece = cut(&shot, 3, 4);
        assert_eq!((piece.width, piece.height), (2, 2));
        assert_eq!(
            piece.pixels,
            [
                12, 13, 14, 15, 16, 17, 18, 19, 32, 33, 34, 35, 36, 37, 38, 39
            ]
        );
        assert_eq!(cut(&shot, 9, 4).width, 0);
        assert_eq!(
            apart(vec![[0, 0, 10, 10], [20, 0, 30, 10], [5, 5, 25, 8]]),
            [[0, 0, 30, 10]]
        );
    }
}
