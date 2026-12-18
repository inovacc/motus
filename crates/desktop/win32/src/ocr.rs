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

/// The picture `times` larger on each side, smoothly. Windows reads small text wrong, and larger it
/// reads it better.
pub fn enlarged(image: &Bgra, times: u32) -> Bgra {
    let (width, height) = (image.width as usize, image.height as usize);
    let times = times.max(1) as usize;
    let mut pixels = Vec::with_capacity(image.pixels.len() * times * times);
    // Where a point of the large side falls on the small one: the two pixels around it and how much
    // of the second, in parts of 2 * times.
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
                let of =
                    |x: usize, y: usize| usize::from(image.pixels[(y * width + x) * 4 + channel]);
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

fn read_here(width: u32, height: u32, pixels: &[u8]) -> Result<(Vec<Line>, bool), OcrError> {
    let os = |call: &'static str| move |e: windows::core::Error| OcrError::Os(call, e.message());
    let limit = OcrEngine::MaxImageDimension().map_err(os("MaxImageDimension"))?;
    if width == 0
        || height == 0
        || width > limit
        || height > limit
        || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4
    {
        return Err(OcrError::Size(limit));
    }
    // The person's languages first; then any OCR language Windows has. None is an answer, not a
    // failure of the call.
    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(engine) => engine,
        Err(_) => {
            let first = OcrEngine::AvailableRecognizerLanguages()
                .ok()
                .and_then(|all| all.into_iter().next())
                .ok_or(OcrError::NoLanguage)?;
            OcrEngine::TryCreateFromLanguage(&first).map_err(|_| OcrError::NoLanguage)?
        }
    };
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

    /// [`drawn`], in a font `size` pixels high, its lines one under the other; `dark`, light on dark.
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
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            CreateFontW, DIB_RGB_COLORS, DT_LEFT, DT_SINGLELINE, DeleteDC, DeleteObject, DrawTextW,
            FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, SelectObject,
            SetBkColor, SetTextColor,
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
            std::slice::from_raw_parts_mut(bits.cast::<u8>(), count).fill(if dark {
                39
            } else {
                255
            });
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
