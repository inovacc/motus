//! Turning captured BGRA pixels into a PNG small enough for an MCP response.

/// RGB pixels, 3 bytes each, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Converts BGRA to RGB and shrinks it (area average) so neither side exceeds `max_side`.
/// Returns the image and the scale: screen pixels per image pixel (1.0 when not shrunk).
pub fn fit(width: u32, height: u32, bgra: &[u8], max_side: u32) -> (Rgb, f64) {
    let longest = width.max(height).max(1);
    let max_side = max_side.max(1);
    if longest <= max_side {
        let pixels = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        return (
            Rgb {
                width,
                height,
                pixels,
            },
            1.0,
        );
    }
    let scale = f64::from(longest) / f64::from(max_side);
    let dw = ((f64::from(width) / scale).round() as u32).max(1);
    let dh = ((f64::from(height) / scale).round() as u32).max(1);
    let mut out = Vec::with_capacity((dw * dh * 3) as usize);
    for dy in 0..dh {
        let y0 = (u64::from(dy) * u64::from(height) / u64::from(dh)) as u32;
        let y1 = ((u64::from(dy + 1) * u64::from(height) / u64::from(dh)) as u32).max(y0 + 1);
        for dx in 0..dw {
            let x0 = (u64::from(dx) * u64::from(width) / u64::from(dw)) as u32;
            let x1 = ((u64::from(dx + 1) * u64::from(width) / u64::from(dw)) as u32).max(x0 + 1);
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            for y in y0..y1.min(height) {
                let row = (y * width) as usize * 4;
                for x in x0..x1.min(width) {
                    let i = row + x as usize * 4;
                    b += u64::from(bgra[i]);
                    g += u64::from(bgra[i + 1]);
                    r += u64::from(bgra[i + 2]);
                    n += 1;
                }
            }
            let n = n.max(1);
            out.extend_from_slice(&[(r / n) as u8, (g / n) as u8, (b / n) as u8]);
        }
    }
    (
        Rgb {
            width: dw,
            height: dh,
            pixels: out,
        },
        f64::from(width) / f64::from(dw),
    )
}

/// Encodes as PNG.
pub fn png(image: &Rgb) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image.pixels)?;
    }
    Ok(out)
}

/// Reads a PNG of 8 bits per channel (RGB, RGBA, grey, grey with alpha) into RGB pixels.
pub fn decode(bytes: &[u8]) -> Result<Rgb, String> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or("the picture is too large")?;
    let mut buffer = vec![0u8; size];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err("the picture is not 8 bits per channel".into());
    }
    let data = &buffer[..info.buffer_size()];
    let pixels: Vec<u8> = match info.color_type {
        png::ColorType::Rgb => data.to_vec(),
        png::ColorType::Rgba => data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&v| [v, v, v]).collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0]])
            .collect(),
        png::ColorType::Indexed => return Err("the picture has a palette; save it as RGB".into()),
    };
    Ok(Rgb {
        width: info.width,
        height: info.height,
        pixels,
    })
}

/// A rectangle in the picture's own pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// What differs between two pictures of the same size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// How many pixels differ by more than the tolerance in some channel.
    pub pixels: u64,
    /// The box around every pixel that differs; none when nothing does.
    pub around: Option<Area>,
    /// The separate regions that changed, largest first, at most 8, each a box of whole cells.
    pub regions: Vec<Area>,
    /// How many regions there were before the list was cut to 8.
    pub regions_found: usize,
}

/// A pixel differs when some channel is further apart than this (a capture of the same screen
/// is byte for byte the same; this lets a re-encoded picture through).
const TOLERANCE: u8 = 16;
/// The side of a cell of the grid on which changed regions are found.
const CELL: u32 = 16;

/// Compares two pictures of the same size. `None` when the sizes differ.
pub fn compare(before: &Rgb, after: &Rgb) -> Option<Change> {
    if (before.width, before.height) != (after.width, after.height) {
        return None;
    }
    let (width, height) = (before.width, before.height);
    let (columns, rows) = (width.div_ceil(CELL).max(1), height.div_ceil(CELL).max(1));
    let mut cells = vec![false; (columns * rows) as usize];
    let (mut pixels, mut left, mut top, mut right, mut bottom) =
        (0u64, u32::MAX, u32::MAX, 0u32, 0u32);
    for y in 0..height {
        for x in 0..width {
            let at = ((y * width + x) * 3) as usize;
            if (0..3).any(|c| before.pixels[at + c].abs_diff(after.pixels[at + c]) > TOLERANCE) {
                pixels += 1;
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
                cells[((y / CELL) * columns + x / CELL) as usize] = true;
            }
        }
    }
    let around = (pixels > 0).then(|| Area {
        x: left,
        y: top,
        width: right - left + 1,
        height: bottom - top + 1,
    });
    // Changed cells that touch (also by a corner) are one region.
    let mut regions: Vec<(u32, Area)> = Vec::new();
    for start in 0..cells.len() {
        if !cells[start] {
            continue;
        }
        cells[start] = false;
        let (mut stack, mut count) = (vec![start as u32], 0u32);
        let (mut c0, mut r0, mut c1, mut r1) = (u32::MAX, u32::MAX, 0u32, 0u32);
        while let Some(cell) = stack.pop() {
            let (column, row) = (cell % columns, cell / columns);
            count += 1;
            (c0, r0, c1, r1) = (c0.min(column), r0.min(row), c1.max(column), r1.max(row));
            for (dc, dr) in [
                (-1i64, -1i64),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (nc, nr) = (i64::from(column) + dc, i64::from(row) + dr);
                if nc < 0 || nr < 0 || nc >= i64::from(columns) || nr >= i64::from(rows) {
                    continue;
                }
                let next = (nr as u32 * columns + nc as u32) as usize;
                if cells[next] {
                    cells[next] = false;
                    stack.push(next as u32);
                }
            }
        }
        let (x, y) = (c0 * CELL, r0 * CELL);
        regions.push((
            count,
            Area {
                x,
                y,
                width: ((c1 + 1) * CELL).min(width) - x,
                height: ((r1 + 1) * CELL).min(height) - y,
            },
        ));
    }
    regions.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.y.cmp(&b.1.y))
            .then(a.1.x.cmp(&b.1.x))
    });
    let regions_found = regions.len();
    Some(Change {
        pixels,
        around,
        regions: regions.into_iter().take(8).map(|(_, area)| area).collect(),
        regions_found,
    })
}

#[cfg(test)]
mod compare_tests {
    use super::*;

    fn grey(width: u32, height: u32) -> Rgb {
        Rgb {
            width,
            height,
            pixels: vec![90; (width * height * 3) as usize],
        }
    }

    fn paint(image: &mut Rgb, area: Area, value: u8) {
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                let at = ((y * image.width + x) * 3) as usize;
                image.pixels[at..at + 3].fill(value);
            }
        }
    }

    #[test]
    fn two_pictures_say_how_much_changed_and_where_and_a_faint_difference_is_none() {
        let before = grey(200, 100);
        assert_eq!(
            compare(&before, &grey(100, 100)),
            None,
            "another size is not compared"
        );
        let same = compare(&before, &before.clone()).expect("the same size");
        assert_eq!((same.pixels, same.around, same.regions.len()), (0, None, 0));
        let mut faint = before.clone();
        paint(
            &mut faint,
            Area {
                x: 0,
                y: 0,
                width: 200,
                height: 100,
            },
            100,
        );
        assert_eq!(
            compare(&before, &faint).expect("the same size").pixels,
            0,
            "within the tolerance"
        );

        let mut after = before.clone();
        let (button, mark) = (
            Area {
                x: 20,
                y: 10,
                width: 40,
                height: 20,
            },
            Area {
                x: 180,
                y: 90,
                width: 5,
                height: 5,
            },
        );
        paint(&mut after, button, 255);
        paint(&mut after, mark, 0);
        let change = compare(&before, &after).expect("the same size");
        assert_eq!(change.pixels, 40 * 20 + 25);
        assert_eq!(
            change.around,
            Some(Area {
                x: 20,
                y: 10,
                width: 165,
                height: 85
            })
        );
        assert_eq!(change.regions_found, 2);
        // Whole cells of 16: the button covers cells 1..=3 by 0..=1, the mark the last cell.
        assert_eq!(
            change.regions,
            [
                Area {
                    x: 16,
                    y: 0,
                    width: 48,
                    height: 32
                },
                Area {
                    x: 176,
                    y: 80,
                    width: 16,
                    height: 16
                }
            ]
        );
        let read = decode(&png(&after).expect("encodes")).expect("decodes");
        assert_eq!(read, after, "a picture written and read back is the same");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Vec<u8> {
        (0..w * h).flat_map(|_| bgra).collect()
    }

    #[test]
    fn small_images_keep_size_and_swap_channels() {
        let (img, scale) = fit(2, 1, &[1, 2, 3, 0, 4, 5, 6, 0], 10);
        assert_eq!(scale, 1.0);
        assert_eq!(img.pixels, vec![3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn large_images_shrink_to_the_limit_and_average() {
        let (img, scale) = fit(4000, 2000, &solid(4000, 2000, [10, 20, 30, 0]), 1000);
        assert_eq!((img.width, img.height), (1000, 500));
        assert!((scale - 4.0).abs() < 1e-9);
        assert!(
            img.pixels
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| *p == [30, 20, 10])
        );
        // A checkerboard averages to grey.
        let checker: Vec<u8> = (0..4u32 * 4)
            .flat_map(|i| {
                if (i % 4 + i / 4) % 2 == 0 {
                    [0, 0, 0, 0]
                } else {
                    [200, 200, 200, 0]
                }
            })
            .collect();
        let (img, _) = fit(4, 4, &checker, 2);
        assert!(img.pixels.iter().all(|&v| v == 100), "{:?}", img.pixels);
    }

    #[test]
    fn png_has_signature_and_decodes() {
        let (img, _) = fit(3, 2, &solid(3, 2, [0, 128, 255, 0]), 10);
        let bytes = png(&img).expect("encodes");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let reader = decoder.read_info().expect("decodes");
        assert_eq!((reader.info().width, reader.info().height), (3, 2));
    }
}
