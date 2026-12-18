//! Screen capture through GDI. [`capture`] copies the screen (`BitBlt` from the screen DC): it
//! reads what is on screen, so a window covered by another shows the cover.
//! [`capture_window`] asks one window for its own picture (`PrintWindow`), covered or not.
//! Minimized windows and DRM-protected content come out black or absent. Windows Graphics
//! Capture is the planned primary path (docs/KNOWN_LIMITATIONS.md).

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsHungAppWindow};

use crate::{Error, Rect};

/// A captured image: `width * height` pixels, 4 bytes each in B, G, R, unused order, rows top
/// to bottom.
pub struct Bgra {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The largest area captured in one call (64 megapixels, 256 MiB of pixels), so a bad rectangle
/// cannot exhaust memory.
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// Copies the screen pixels inside `area` (physical virtual-desktop coordinates).
pub fn capture(area: Rect) -> Result<Bgra, Error> {
    drawn(area.width, area.height, |memory, screen| {
        // SAFETY: copies from the screen context into the memory one, both live for the call.
        unsafe {
            BitBlt(
                memory,
                0,
                0,
                area.width,
                area.height,
                Some(screen),
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(|e| Error::os("BitBlt", &e))
    })
}

/// A picture of `width` by `height` that `draw` puts into a memory device context; `draw` is also
/// given the context of the screen.
fn drawn(
    width: i32,
    height: i32,
    draw: impl FnOnce(HDC, HDC) -> Result<(), Error>,
) -> Result<Bgra, Error> {
    if width <= 0 || height <= 0 {
        return Err(Error::new("capture", "the area is empty"));
    }
    let pixels = u64::from(width.unsigned_abs()) * u64::from(height.unsigned_abs());
    if pixels > MAX_PIXELS {
        return Err(Error::new(
            "capture",
            format!("{pixels} pixels exceeds the limit"),
        ));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // negative: top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every handle created here is released on every path below; `bits` points into the
    // DIB section, valid until DeleteObject, and is read for exactly width*height*4 bytes.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err(Error::new("GetDC", "no screen device context"));
        }
        let memory = CreateCompatibleDC(Some(screen));
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(memory);
                ReleaseDC(None, screen);
                return Err(Error::os("CreateDIBSection", &e));
            }
        };
        let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
        let result = match draw(memory, screen) {
            Ok(()) if !bits.is_null() => {
                let len = (pixels * 4) as usize;
                let data = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                Ok(Bgra {
                    width: width.unsigned_abs(),
                    height: height.unsigned_abs(),
                    pixels: data,
                })
            }
            Ok(()) => Err(Error::new("CreateDIBSection", "no pixel buffer")),
            Err(e) => Err(e),
        };
        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        result
    }
}
/// The window draws its whole content, as its program and the compositor have it
/// (`PW_RENDERFULLCONTENT`, not named by the bindings).
const WHOLE_CONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// The pixels of one window alone inside `area` (physical virtual-desktop coordinates, within the
/// window), whatever is over it on the screen: nothing is moved or brought in front (BUG-216).
/// What the window shows in windows of its own (a dropdown, a dialog) is not in it.
///
/// An error when the program does not answer, when Windows does not draw the window, and when
/// every pixel is the same: such a picture shows nothing and is not told from a failed one.
pub fn capture_window(id: crate::window::WindowId, area: Rect) -> Result<Bgra, Error> {
    let hwnd = id.hwnd();
    // SAFETY: only reads the state Windows keeps for the window's thread.
    if unsafe { IsHungAppWindow(hwnd) }.as_bool() {
        return Err(Error::new("capture_window", "the program does not answer"));
    }
    let mut frame = RECT::default();
    // SAFETY: `frame` outlives the call.
    unsafe { GetWindowRect(hwnd, &raw mut frame) }.map_err(|e| Error::os("GetWindowRect", &e))?;
    let whole = Rect {
        x: frame.left,
        y: frame.top,
        width: frame.right.saturating_sub(frame.left),
        height: frame.bottom.saturating_sub(frame.top),
    };
    let all = drawn(whole.width, whole.height, |memory, _screen| {
        // SAFETY: draws into the memory context made for this call, the size of the window.
        if unsafe { PrintWindow(hwnd, memory, WHOLE_CONTENT) }.as_bool() {
            Ok(())
        } else {
            Err(Error::new("PrintWindow", "Windows did not draw the window"))
        }
    })?;
    let part = crop(&all, whole, area)
        .ok_or_else(|| Error::new("capture_window", "the area is not inside the window"))?;
    if of_one_colour(&part.pixels) {
        return Err(Error::new(
            "capture_window",
            "the window gave a picture of one colour",
        ));
    }
    Ok(part)
}

/// The part of `image`, which lies at `whole`, that is inside `area`; `None` when `area` is not
/// wholly in it.
fn crop(image: &Bgra, whole: Rect, area: Rect) -> Option<Bgra> {
    let left = usize::try_from(area.x.checked_sub(whole.x)?).ok()?;
    let top = usize::try_from(area.y.checked_sub(whole.y)?).ok()?;
    let width = usize::try_from(area.width).ok()?;
    let height = usize::try_from(area.height).ok()?;
    let (full, rows) = (image.width as usize, image.height as usize);
    if width == 0
        || height == 0
        || left.checked_add(width)? > full
        || top.checked_add(height)? > rows
    {
        return None;
    }
    let mut pixels = Vec::with_capacity(width.checked_mul(height)?.checked_mul(4)?);
    for row in image.pixels.chunks_exact(full * 4).skip(top).take(height) {
        pixels.extend_from_slice(&row[left * 4..(left + width) * 4]);
    }
    Some(Bgra {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        pixels,
    })
}

/// Whether every pixel has the same blue, green and red; the fourth byte says nothing.
fn of_one_colour(pixels: &[u8]) -> bool {
    let mut all = pixels.as_chunks::<4>().0.iter().map(|p| &p[..3]);
    all.next().is_none_or(|first| all.all(|p| p == first))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// 3 by 2 pixels, each with its number in every byte.
    fn numbered() -> Bgra {
        Bgra {
            width: 3,
            height: 2,
            pixels: (0..6u8).flat_map(|n| [n; 4]).collect(),
        }
    }

    #[test]
    fn a_part_of_a_window_is_cut_at_its_edges_and_not_past_them() {
        let whole = at(-100, 50, 3, 2);
        let part = crop(&numbered(), whole, at(-99, 51, 2, 1)).expect("inside");
        assert_eq!((part.width, part.height), (2, 1));
        assert_eq!(part.pixels, [4, 4, 4, 4, 5, 5, 5, 5]);
        assert_eq!(
            crop(&numbered(), whole, whole).expect("all of it").pixels,
            numbered().pixels
        );
        for past in [
            at(-101, 50, 2, 2),
            at(-100, 49, 2, 2),
            at(-99, 50, 3, 2),
            at(-100, 51, 3, 2),
            at(-100, 50, 0, 2),
            at(-100, 50, -1, 2),
            at(i32::MAX, 50, 1, 1),
        ] {
            assert!(crop(&numbered(), whole, past).is_none(), "{past:?}");
        }
    }

    #[test]
    fn a_picture_of_one_colour_is_told_whatever_its_fourth_byte() {
        assert!(of_one_colour(&[]));
        assert!(of_one_colour(&[0, 0, 0, 0, 0, 0, 0, 255]));
        assert!(!of_one_colour(&[0, 0, 0, 0, 0, 0, 1, 0]));
    }

    /// Looks at the windows open now, changing nothing: prints ids, sizes, times and whether a
    /// picture came, never a title or a pixel. A window that may ask a secret is left out.
    #[test]
    #[ignore = "reads the windows open on this desktop; changes nothing"]
    fn the_windows_open_now_give_their_own_picture() {
        for window in crate::window::list_windows().expect("the windows") {
            if window.minimized
                || crate::window::secret_window_on(window.bounds).expect("the secret windows")
            {
                continue;
            }
            let start = std::time::Instant::now();
            let shot = capture_window(window.id, window.bounds);
            let told = match &shot {
                Ok(shot) => {
                    let mut seen: Vec<&[u8]> = shot
                        .pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| &p[..3])
                        .collect();
                    seen.sort_unstable();
                    seen.dedup();
                    format!("{} colours", seen.len())
                }
                Err(why) => why.to_string(),
            };
            println!(
                "window {} {}x{}: {told}, {} ms",
                window.id.0,
                window.bounds.width,
                window.bounds.height,
                start.elapsed().as_millis()
            );
        }
    }
}
