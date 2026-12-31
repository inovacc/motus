//! Reading the text of a picture with the OCR Windows carries (`Windows.Media.Ocr`): no network,
//! no model, nothing installed by Motus (BACKLOG M-22). The languages are the ones the person
//! has in Windows; a machine with none says so.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use crate::capture::Bgra;

/// One line of text read from a picture, and the box around it in the picture's pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub words: Vec<Word>,
    pub text: String,
    /// left, top, right, bottom.
    pub place: [i32; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    pub place: [i32; 4],
}

/// Why a picture's text was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrError {
    /// Windows has no OCR language for this person.
    NoLanguage,
    /// The picture is empty, or wider or taller than the engine reads (the number is its limit).
    Size(u32),
    /// Windows refused: the call and what it said.
    Os(&'static str, String),
}

/// The most lines one reading answers.
pub const MAX_LINES: usize = 500;

/// Reads the text of `image`, top to bottom: at most [`MAX_LINES`] lines, and whether there were
/// more. Runs on a thread of its own, so the caller's thread needs no particular COM state.
pub fn read(image: &Bgra) -> Result<(Vec<Line>, bool), OcrError> {
    let (width, height, pixels) = (image.width, image.height, image.pixels.clone());
    std::thread::spawn(move || read_here(width, height, &pixels))
        .join()
        .unwrap_or(Err(OcrError::Os(
            "thread",
            "the reading thread ended".to_owned(),
        )))
}

/// What one reading of [`read_timed`] cost: making the engine (zero when one was kept from an
/// earlier reading), the recognition, the whole reading as its caller waits for it, and how many
/// lines were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub engine: std::time::Duration,
    pub recognize: std::time::Duration,
    pub whole: std::time::Duration,
    pub lines: usize,
}

/// Reads `image` `times` times and answers what each reading cost, for measuring (performance
/// mission, W0.2). Without `keep`, each reading is done as [`read`] does it: a copy of the
/// picture, a thread, an engine of its own. With `keep`, one thread reads them all with the
/// engine made for the first.
pub fn read_timed(image: &Bgra, times: usize, keep: bool) -> Result<Vec<Reading>, OcrError> {
    use std::time::{Duration, Instant};
    let ended = || OcrError::Os("thread", "the reading thread ended".to_owned());
    if !keep {
        return (0..times)
            .map(|_| {
                let whole = Instant::now();
                let (width, height, pixels) = (image.width, image.height, image.pixels.clone());
                let (made, read, lines) =
                    std::thread::spawn(move || -> Result<(Duration, Duration, usize), OcrError> {
                        fits(width, height, &pixels)?;
                        let start = Instant::now();
                        let engine = new_engine()?;
                        let made = start.elapsed();
                        let start = Instant::now();
                        let (lines, _) = recognize(&engine, width, height, &pixels)?;
                        Ok((made, start.elapsed(), lines.len()))
                    })
                    .join()
                    .unwrap_or_else(|_| Err(ended()))?;
                Ok(Reading {
                    engine: made,
                    recognize: read,
                    whole: whole.elapsed(),
                    lines,
                })
            })
            .collect();
    }
    let (width, height, pixels) = (image.width, image.height, image.pixels.clone());
    std::thread::spawn(move || -> Result<Vec<Reading>, OcrError> {
        let mut kept: Option<OcrEngine> = None;
        let mut readings = Vec::new();
        for _ in 0..times {
            let whole = Instant::now();
            let (engine, made) = match kept.take() {
                Some(engine) => (engine, Duration::ZERO),
                None => {
                    fits(width, height, &pixels)?;
                    let start = Instant::now();
                    let engine = new_engine()?;
                    (engine, start.elapsed())
                }
            };
            let start = Instant::now();
            let (lines, _) = recognize(&engine, width, height, &pixels)?;
            readings.push(Reading {
                engine: made,
                recognize: start.elapsed(),
                whole: whole.elapsed(),
                lines: lines.len(),
            });
            kept = Some(engine);
        }
        Ok(readings)
    })
    .join()
    .unwrap_or_else(|_| Err(ended()))
}

/// The picture `times` larger on each side, smoothly. Windows reads small text wrong, and larger it
/// reads it better. For `times` of 1 the picture is given as it is.
pub fn enlarged(image: &Bgra, times: u32) -> Bgra {
    let times = times.max(1);
    let length = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
    let (width, height, scale) = (length(image.width), length(image.height), length(times));
    if scale == 1 {
        let bytes = width.saturating_mul(height).saturating_mul(4);
        return Bgra {
            width: image.width,
            height: image.height,
            pixels: image.pixels.get(..bytes).unwrap_or(&image.pixels).to_vec(),
        };
    }
    let large_width = width.saturating_mul(scale);
    let large_height = height.saturating_mul(scale);
    // A length that does not fit saturates, and the allocation then panics (capacity overflow).
    let mut pixels = vec![0; large_width.saturating_mul(large_height).saturating_mul(4)];
    // No bytes when a side is zero: there is nothing to mix, and no last pixel to clamp to.
    if !pixels.is_empty() {
        // Where a point of the large side falls on the small one: the two pixels around it and how
        // much of the second, in parts of 2 * times.
        let between = |at: usize, side: usize| {
            let twice = (2 * at + 1).saturating_sub(scale);
            let (first, part) = (twice / (2 * scale), twice % (2 * scale));
            (first.min(side - 1), (first + 1).min(side - 1), part)
        };
        // For each column of the large picture, where its two source pixels start in a row.
        let columns: Vec<_> = (0..large_width)
            .map(|x| {
                let (x0, x1, right) = between(x, width);
                (x0 * 4, x1 * 4, right)
            })
            .collect();
        let row = |y: usize| between(y, height);
        let whole = 2 * scale;
        let square = whole * whole;
        let (large, small, stride) = (&mut pixels[..], &image.pixels[..], width * 4);
        if square.is_power_of_two() {
            let shift = square.trailing_zeros();
            mix(large, small, stride, &columns, row, whole, |sum| sum >> shift);
        } else {
            mix(large, small, stride, &columns, row, whole, |sum| sum / square);
        }
    }
    Bgra {
        width: image.width.saturating_mul(times),
        height: image.height.saturating_mul(times),
        pixels,
    }
}

/// Writes the bytes of [`enlarged`] into `large`. A row of `small` is `stride` bytes; `columns` and
/// `row` say which two source pixels and what part of the second, in parts of `whole`; `share`
/// divides a weighted sum by `whole * whole`.
fn mix(
    large: &mut [u8],
    small: &[u8],
    stride: usize,
    columns: &[(usize, usize, usize)],
    row: impl Fn(usize) -> (usize, usize, usize),
    whole: usize,
    share: impl Fn(usize) -> usize,
) {
    for (y, line) in large.chunks_exact_mut(columns.len() * 4).enumerate() {
        let (y0, y1, down) = row(y);
        let upper = &small[y0 * stride..][..stride];
        let lower = &small[y1 * stride..][..stride];
        for (out, &(x0, x1, right)) in line.chunks_exact_mut(4).zip(columns) {
            let (a, b) = (&upper[x0..x0 + 4], &upper[x1..x1 + 4]);
            let (c, d) = (&lower[x0..x0 + 4], &lower[x1..x1 + 4]);
            for (channel, byte) in out.iter_mut().enumerate() {
                let top =
                    usize::from(a[channel]) * (whole - right) + usize::from(b[channel]) * right;
                let low =
                    usize::from(c[channel]) * (whole - right) + usize::from(d[channel]) * right;
                let mixed = share(top * (whole - down) + low * down);
                *byte = u8::try_from(mixed).unwrap_or(u8::MAX);
            }
        }
    }
}

/// The tags of the OCR languages Windows has installed (`en-US`, ...); empty when there is none
/// or they cannot be listed.
pub fn languages() -> Vec<String> {
    std::thread::spawn(|| {
        OcrEngine::AvailableRecognizerLanguages()
            .map(|all| {
                all.into_iter()
                    .filter_map(|language| language.LanguageTag().ok())
                    .map(|tag| tag.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
    .join()
    .unwrap_or_default()
}

/// A Windows error as this module tells it, with the call that gave it.
fn os(call: &'static str) -> impl Fn(windows::core::Error) -> OcrError {
    move |e| OcrError::Os(call, e.message())
}

fn read_here(width: u32, height: u32, pixels: &[u8]) -> Result<(Vec<Line>, bool), OcrError> {
    fits(width, height, pixels)?;
    recognize(&new_engine()?, width, height, pixels)
}

/// Whether a picture of this size and these bytes can be read at all.
fn fits(width: u32, height: u32, pixels: &[u8]) -> Result<(), OcrError> {
    let limit = OcrEngine::MaxImageDimension().map_err(os("MaxImageDimension"))?;
    if width == 0
        || height == 0
        || width > limit
        || height > limit
        || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4
    {
        return Err(OcrError::Size(limit));
    }
    Ok(())
}

/// The engine that reads: made once per reading by [`read`].
fn new_engine() -> Result<OcrEngine, OcrError> {
    // The person's languages first; then any OCR language Windows has. None is an answer, not a
    // failure of the call.
    match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(engine) => Ok(engine),
        Err(_) => {
            let first = OcrEngine::AvailableRecognizerLanguages()
                .ok()
                .and_then(|all| all.into_iter().next())
                .ok_or(OcrError::NoLanguage)?;
            OcrEngine::TryCreateFromLanguage(&first).map_err(|_| OcrError::NoLanguage)
        }
    }
}

/// One reading of the picture with `engine`.
fn recognize(
    engine: &OcrEngine,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<(Vec<Line>, bool), OcrError> {
    let writer = DataWriter::new().map_err(os("DataWriter"))?;
    writer.WriteBytes(pixels).map_err(os("WriteBytes"))?;
    let buffer = writer.DetachBuffer().map_err(os("DetachBuffer"))?;
    let (w, h) = (
        i32::try_from(width).unwrap_or(i32::MAX),
        i32::try_from(height).unwrap_or(i32::MAX),
    );
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w,
        h,
        BitmapAlphaMode::Ignore,
    )
    .map_err(os("CreateCopyWithAlphaFromBuffer"))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(os("RecognizeAsync"))?
        .get()
        .map_err(os("RecognizeAsync"))?;
    let mut lines = Vec::new();
    let mut more = false;
    for line in result.Lines().map_err(os("Lines"))? {
        if lines.len() == MAX_LINES {
            more = true;
            break;
        }
        let mut place: Option<[f32; 4]> = None;
        let mut words = Vec::new();
        for word in line.Words().map_err(os("Words"))? {
            let r = word.BoundingRect().map_err(os("BoundingRect"))?;
            let (right, bottom) = (r.X + r.Width, r.Y + r.Height);
            #[allow(clippy::cast_possible_truncation)]
            words.push(Word {
                text: word.Text().map_err(os("Text"))?.to_string(),
                place: [
                    r.X.floor() as i32,
                    r.Y.floor() as i32,
                    right.ceil() as i32,
                    bottom.ceil() as i32,
                ],
            });
            place = Some(match place {
                None => [r.X, r.Y, right, bottom],
                Some([l, t, rr, b]) => [l.min(r.X), t.min(r.Y), rr.max(right), b.max(bottom)],
            });
        }
        let [l, t, r, b] = place.unwrap_or_default();
        #[allow(clippy::cast_possible_truncation)]
        lines.push(Line {
            words,
            text: line.Text().map_err(os("Text"))?.to_string(),
            place: [
                l.floor() as i32,
                t.floor() as i32,
                r.ceil() as i32,
                b.ceil() as i32,
            ],
        });
    }
    Ok((lines, more))
}

/// The longest side [`picture`] draws.
pub const PICTURE_SIDE: u32 = 8_192;

/// A white `width` by `height` picture with `text` drawn in black, Segoe UI `size` pixels high, its
/// lines one under the other. Drawn in memory: no window and nothing of the screen, so it serves
/// to measure the reading and the cover without a desktop (performance mission, W0.2). `None`
/// when a side is zero or over [`PICTURE_SIDE`].
pub fn picture(text: &str, width: u32, height: u32, size: u32) -> Option<Bgra> {
    let side = |value: u32| {
        (1..=PICTURE_SIDE)
            .contains(&value)
            .then(|| i32::try_from(value).ok())
            .flatten()
    };
    Some(drawn_as(
        text,
        side(width)?,
        side(height)?,
        side(size)?,
        windows::core::w!("Segoe UI"),
        false,
    ))
}

/// A white picture with `text` drawn in black in a font `size` pixels high, its lines one under the
/// other, in memory: no window and nothing of the screen. `dark`, light on dark.
fn drawn_as(
    text: &str,
    width: i32,
    height: i32,
    size: i32,
    face: windows::core::PCWSTR,
    dark: bool,
) -> Bgra {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        DIB_RGB_COLORS, DT_LEFT, DT_SINGLELINE, DeleteDC, DeleteObject, DrawTextW, FONT_CHARSET,
        FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, SelectObject, SetBkColor,
        SetTextColor,
    };
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap(),
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let count = usize::try_from(width * height * 4).unwrap();
    // SAFETY: a memory DC and a DIB section of this thread, released before returning; the
    // bits are read while the section lives.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let section = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("a DIB section");
        std::slice::from_raw_parts_mut(bits.cast::<u8>(), count).fill(if dark { 39 } else { 255 });
        let font = CreateFontW(
            size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            FONT_CHARSET(1),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(4),
            0,
            face,
        );
        let old_bitmap = SelectObject(dc, section.into());
        let old_font = SelectObject(dc, font.into());
        let (ink, paper) = if dark {
            (0x00FF_FFFF, 0x0027_2727)
        } else {
            (0, 0x00FF_FFFF)
        };
        SetBkColor(dc, COLORREF(paper));
        SetTextColor(dc, COLORREF(ink));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            left: 20,
            top: 20,
            right: width - 20,
            bottom: height - 20,
        };
        // No text, no call: with an empty text the program ended with an access violation inside
        // the call (seen 2026-12-30 with the blank page of `motus measure`).
        if !wide.is_empty() {
            DrawTextW(
                dc,
                &mut wide,
                &mut rect,
                if text.contains('\n') {
                    DT_LEFT
                } else {
                    DT_LEFT | DT_SINGLELINE
                },
            );
        }
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), count).to_vec();
        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        Bgra {
            width: u32::try_from(width).unwrap(),
            height: u32::try_from(height).unwrap(),
            pixels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white picture with `text` drawn in black, in memory: no window and nothing of the screen.
    fn drawn(text: &str, width: i32, height: i32) -> Bgra {
        drawn_as(
            text,
            width,
            height,
            56,
            windows::core::w!("Segoe UI"),
            false,
        )
    }

    #[test]
    fn the_text_drawn_on_a_picture_is_read_with_its_place() {
        let picture = drawn("Invoice 4217 ready", 640, 120);
        let (lines, more) = match read(&picture) {
            Err(OcrError::NoLanguage) => {
                eprintln!("NOT RUN: Windows has no OCR language here");
                return;
            }
            other => other.expect("a reading"),
        };
        assert!(!more);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].text, "Invoice 4217 ready");
        let [left, top, right, bottom] = lines[0].place;
        assert!(
            left >= 10 && top >= 10 && right <= 630 && bottom <= 110 && right - left > 200,
            "{:?}",
            lines[0].place
        );
        // A blank picture has no lines.
        let blank = Bgra {
            width: 200,
            height: 100,
            pixels: vec![255; 200 * 100 * 4],
        };
        assert_eq!(read(&blank).expect("a reading"), (Vec::new(), false));
    }

    #[test]
    fn a_kept_engine_is_made_once_and_each_reading_reads_the_same() {
        let picture = drawn("Invoice 4217 ready", 640, 120);
        let kept = match read_timed(&picture, 3, true) {
            Err(OcrError::NoLanguage) => {
                eprintln!("NOT RUN: Windows has no OCR language here");
                return;
            }
            other => other.expect("three readings"),
        };
        assert_eq!(kept.len(), 3);
        assert!(kept.iter().all(|reading| reading.lines == 1), "{kept:?}");
        // Only the first reading made an engine.
        assert!(kept[0].engine > std::time::Duration::ZERO, "{kept:?}");
        assert_eq!(kept[1].engine, std::time::Duration::ZERO);
        assert_eq!(kept[2].engine, std::time::Duration::ZERO);
        // The whole of a reading is never less than its two parts.
        assert!(
            kept.iter()
                .all(|reading| reading.whole >= reading.engine + reading.recognize),
            "{kept:?}"
        );
        // Without keeping, each reading makes its own.
        let made = read_timed(&picture, 2, false).expect("two readings");
        assert!(
            made.iter()
                .all(|reading| reading.engine > std::time::Duration::ZERO && reading.lines == 1),
            "{made:?}"
        );
        // No reading asked, none given; a picture that cannot be read is refused before any.
        assert!(read_timed(&picture, 0, true).expect("none").is_empty());
        let bad = Bgra {
            width: 10,
            height: 10,
            pixels: vec![0; 7],
        };
        assert!(matches!(read_timed(&bad, 1, true), Err(OcrError::Size(_))));
    }

    #[test]
    fn a_picture_is_drawn_up_to_its_longest_side_and_not_past_it() {
        assert!(picture("a", 0, 10, 20).is_none());
        assert!(picture("a", 10, 0, 20).is_none());
        assert!(picture("a", 10, 10, 0).is_none());
        assert!(picture("a", PICTURE_SIDE + 1, 1, 20).is_none());
        assert!(picture("a", 1, PICTURE_SIDE + 1, 20).is_none());
        let widest = picture("a", PICTURE_SIDE, 1, 20).expect("the longest side");
        assert_eq!(widest.pixels.len(), PICTURE_SIDE as usize * 4);
        let small = picture("Invoice", 320, 64, 28).expect("a picture");
        assert_eq!(
            (small.width, small.height, small.pixels.len()),
            (320, 64, 320 * 64 * 4)
        );
        assert!(
            small.pixels.iter().any(|byte| *byte != 255),
            "the text was drawn"
        );
        // No text gives a white picture.
        let blank = picture("", 64, 32, 20).expect("a blank picture");
        assert_eq!(blank.pixels.len(), 64 * 32 * 4);
        assert!(blank.pixels.iter().all(|byte| *byte == 255));
    }

    #[test]
    #[ignore = "prints how Windows reads small text, as it is and enlarged; a measurement"]
    fn how_small_text_is_read() {
        let form = "Name:        Ana Example\nE-mail:      ana.example@example.com\nCPF:         529.982.247-25\nCard:        4111 1111 1111 1111\nCard:        5500 0000 0000 0004\nPhone:       (11) 91234-5678\nPassword:    open-sesame\nPassport:    AB123456\nCity:        Sample Town\nOrder:       2026-12-18, 3 items";
        // Another text to measure, such as one with keys, which have no place in the source.
        let other = std::env::var("MOTUS_OCR_FORM")
            .ok()
            .map(|path| std::fs::read_to_string(path).expect("the text to draw"));
        let form = other.as_deref().unwrap_or(form);
        let (width, height) = if other.is_some() {
            (1200, 600)
        } else {
            (500, 280)
        };
        for (face, name) in [
            (windows::core::w!("Consolas"), "Consolas"),
            (windows::core::w!("Segoe UI"), "Segoe UI"),
        ] {
            for (size, dark) in [(-13, true), (-13, false), (-16, true)] {
                let shot = drawn_as(form, width, height, size, face, dark);
                for times in [1, 2, 3] {
                    let start = std::time::Instant::now();
                    let (lines, _) = read(&enlarged(&shot, times)).expect("a reading");
                    println!(
                        "== {name} {size} dark={dark} x{times} {} ms",
                        start.elapsed().as_millis()
                    );
                    for line in lines {
                        println!("{:?} {}", line.place, line.text);
                    }
                }
            }
        }
    }

    /// The first form of [`enlarged`], the reference its bytes are compared with.
    fn enlarged_one_byte_at_a_time(image: &Bgra, times: u32) -> Bgra {
        let (width, height) = (image.width as usize, image.height as usize);
        let times = times.max(1) as usize;
        let mut pixels = Vec::with_capacity(image.pixels.len() * times * times);
        // Where a point of the large side falls on the small one: the two pixels around it and how
        // much of the second, in parts of 2 * times.
        let between = |at: usize, side: usize| {
            let twice = (2 * at + 1).saturating_sub(times);
            let (first, part) = (twice / (2 * times), twice % (2 * times));
            (first.min(side - 1), (first + 1).min(side - 1), part)
        };
        let columns: Vec<_> = (0..width * times).map(|x| between(x, width)).collect();
        let whole = 2 * times;
        for y in 0..height * times {
            let (y0, y1, down) = between(y, height);
            for (x0, x1, right) in &columns {
                for channel in 0..4 {
                    let of = |x: usize, y: usize| {
                        usize::from(image.pixels[(y * width + x) * 4 + channel])
                    };
                    let top = of(*x0, y0) * (whole - right) + of(*x1, y0) * right;
                    let low = of(*x0, y1) * (whole - right) + of(*x1, y1) * right;
                    let mixed = (top * (whole - down) + low * down) / (whole * whole);
                    pixels.push(u8::try_from(mixed).unwrap_or(u8::MAX));
                }
            }
        }
        Bgra {
            width: image.width * times as u32,
            height: image.height * times as u32,
            pixels,
        }
    }

    /// A picture of bytes that look random and are the same on every run.
    fn speckled(width: u32, height: u32) -> Bgra {
        let mut state = width.wrapping_mul(31).wrapping_add(height);
        let pixels = (0..width * height * 4)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                state.to_be_bytes()[0]
            })
            .collect();
        Bgra {
            width,
            height,
            pixels,
        }
    }

    /// Both forms give the same size and the same bytes.
    fn same_as_the_reference(image: &Bgra, times: u32) {
        let fast = enlarged(image, times);
        let reference = enlarged_one_byte_at_a_time(image, times);
        let case = format!("{}x{} x{times}", image.width, image.height);
        assert_eq!(
            (fast.width, fast.height),
            (reference.width, reference.height),
            "{case}"
        );
        assert_eq!(fast.pixels, reference.pixels, "{case}");
    }

    #[test]
    fn the_fast_enlarging_gives_the_same_bytes_as_the_reference() {
        let sizes = [
            (1, 1),
            (1, 5),
            (5, 1),
            (2, 2),
            (3, 7),
            (64, 48),
            (257, 131),
        ];
        for (width, height) in sizes {
            let picture = speckled(width, height);
            for times in 1..=5 {
                same_as_the_reference(&picture, times);
            }
        }
    }

    #[test]
    fn a_picture_of_one_colour_stays_that_colour() {
        let colour: [u8; 4] = [12, 130, 255, 7];
        let picture = Bgra {
            width: 9,
            height: 6,
            pixels: colour.repeat(9 * 6),
        };
        for times in [2, 3] {
            let large = enlarged(&picture, times);
            let count = usize::try_from(9 * times * 6 * times).unwrap();
            assert_eq!(large.pixels, colour.repeat(count), "x{times}");
        }
    }

    #[test]
    fn times_of_one_and_of_zero_give_the_picture_itself() {
        let picture = speckled(17, 11);
        for times in [0, 1] {
            let same = enlarged(&picture, times);
            assert_eq!((same.width, same.height), (17, 11), "x{times}");
            assert_eq!(same.pixels, picture.pixels, "x{times}");
        }
    }

    #[test]
    fn a_picture_with_no_width_or_no_height_gives_no_pixels_and_does_not_panic() {
        for (width, height) in [(0, 0), (0, 4), (4, 0)] {
            let picture = speckled(width, height);
            for times in [1, 2] {
                assert!(enlarged(&picture, times).pixels.is_empty());
                same_as_the_reference(&picture, times);
            }
        }
    }

    #[test]
    fn the_edges_repeat_the_outermost_pixels() {
        let (first, last): ([u8; 4], [u8; 4]) = ([10, 20, 30, 40], [200, 150, 100, 50]);
        let picture = Bgra {
            width: 2,
            height: 1,
            pixels: [first, last].concat(),
        };
        let large = enlarged(&picture, 2);
        assert_eq!(large.pixels.first_chunk::<4>(), Some(&first));
        assert_eq!(large.pixels.last_chunk::<4>(), Some(&last));
        same_as_the_reference(&picture, 2);
    }

    #[test]
    fn a_picture_with_no_size_or_the_wrong_bytes_is_refused() {
        for bad in [
            Bgra {
                width: 0,
                height: 10,
                pixels: Vec::new(),
            },
            Bgra {
                width: 10,
                height: 10,
                pixels: vec![0; 7],
            },
            Bgra {
                width: 100_000,
                height: 1,
                pixels: vec![0; 400_000],
            },
        ] {
            assert!(matches!(read(&bad), Err(OcrError::Size(_))));
        }
    }
}
