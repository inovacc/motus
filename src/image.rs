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
