//! Screen capture through GDI (`BitBlt` from the screen DC). It reads what is on screen, so a
//! window covered by another shows the cover; minimized windows and DRM-protected content
//! come out black or absent. Windows Graphics Capture is the planned primary path
//! (docs/KNOWN_LIMITATIONS.md).

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};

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
    if area.width <= 0 || area.height <= 0 {
        return Err(Error::new("capture", "the area is empty"));
    }
    let pixels = u64::from(area.width.unsigned_abs()) * u64::from(area.height.unsigned_abs());
    if pixels > MAX_PIXELS {
        return Err(Error::new(
            "capture",
            format!("{pixels} pixels exceeds the limit"),
        ));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: area.width,
            biHeight: -area.height, // negative: top-down rows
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
        let copied = BitBlt(
            memory,
            0,
            0,
            area.width,
            area.height,
            Some(screen),
            area.x,
            area.y,
            SRCCOPY | CAPTUREBLT,
        );
        let result = match copied {
            Ok(()) if !bits.is_null() => {
                let len = (pixels * 4) as usize;
                let data = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                Ok(Bgra {
                    width: area.width.unsigned_abs(),
                    height: area.height.unsigned_abs(),
                    pixels: data,
                })
            }
            Ok(()) => Err(Error::new("CreateDIBSection", "no pixel buffer")),
            Err(e) => Err(Error::os("BitBlt", &e)),
        };
        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        result
    }
}
