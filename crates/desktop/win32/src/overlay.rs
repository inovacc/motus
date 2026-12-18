//! A picture laid over the screen that lets clicks through and that no capture holds: the grid over
//! the window in front and the outline of what Motus is about to act on (BACKLOG M-93). The window
//! belongs to the thread that made it, which calls [`Overlay::pump`] now and then.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SW_HIDE, ShowWindow,
    TranslateMessage,
};

use crate::border::{Rgb, create_window, lay, raise};
use crate::{Error, Rect};

/// How wide an outline is, in physical pixels.
const OUTLINE: i32 = 4;
/// The least side of an outline: one around a point, or around a very small control, is still seen.
const LEAST: i32 = 24;

/// One picture over the screen; hidden until [`Overlay::show`].
pub struct Overlay {
    hwnd: HWND,
}

impl Overlay {
    /// An error when Windows cannot keep it out of captures (before Windows 10 2004): it would then
    /// be in what Motus reads.
    pub fn new() -> Result<Self, Error> {
        let (hwnd, kept_out) = create_window()?;
        let overlay = Self { hwnd };
        if kept_out {
            Ok(overlay)
        } else {
            Err(Error::new(
                "Overlay::new",
                "this Windows cannot keep it out of screen captures",
            ))
        }
    }

    /// Shows `pixels` (premultiplied `0xAARRGGBB`, rows top to bottom) over `at`.
    pub fn show(&self, at: Rect, pixels: &[u32]) -> Result<(), Error> {
        lay(self.hwnd, at, pixels)?;
        raise(self.hwnd);
        Ok(())
    }

    pub fn hide(&self) {
        // SAFETY: a window of this thread.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }

    /// Hands this thread's window messages on, so its windows never look hung to Windows.
    pub fn pump() {
        let mut msg = MSG::default();
        // SAFETY: `msg` is a valid MSG; PeekMessageW with PM_REMOVE takes one message if any.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: `msg` was filled by PeekMessageW.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: the window was created on this thread (`HWND` keeps `Overlay` off others) and is
        // destroyed once.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Where the outline of `part` goes: just outside it, and never smaller than can be seen.
pub fn around(part: Rect) -> Rect {
    let side = |from: i32, length: i32| {
        let wide = length.max(LEAST).saturating_add(2 * OUTLINE);
        (from.saturating_sub(wide.saturating_sub(length) / 2), wide)
    };
    let (x, width) = side(part.x, part.width);
    let (y, height) = side(part.y, part.height);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// The pixels of an outline that fills an area of this size, its inside left clear.
pub fn outline(width: i32, height: i32, [r, g, b]: Rgb) -> Vec<u32> {
    let ink = u32::from_be_bytes([0xFF, r, g, b]);
    (0..height.max(0))
        .flat_map(|y| (0..width.max(0)).map(move |x| (x, y)))
        .map(|(x, y)| {
            let edge = x.min(y).min(width - 1 - x).min(height - 1 - y);
            if edge < OUTLINE { ink } else { 0 }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outline_is_outside_its_control_and_a_point_gets_one_too() {
        let button = Rect {
            x: 100,
            y: 50,
            width: 80,
            height: 30,
        };
        let at = around(button);
        assert_eq!((at.x, at.y, at.width, at.height), (96, 46, 88, 38));
        let point = Rect {
            x: 10,
            y: 10,
            width: 0,
            height: 0,
        };
        let at = around(point);
        assert_eq!((at.x, at.y, at.width, at.height), (-6, -6, 32, 32));
    }

    #[test]
    fn an_outline_is_solid_at_its_edge_and_clear_inside() {
        let pixels = outline(20, 12, [1, 2, 3]);
        assert_eq!(pixels.len(), 240);
        assert_eq!(pixels[0], 0xFF01_0203);
        assert_eq!(pixels[3 * 20 + 10], 0xFF01_0203, "the fourth row");
        assert_eq!(pixels[4 * 20 + 10], 0, "the fifth");
        assert!(outline(0, 5, [0; 3]).is_empty());
        assert!(outline(-1, 5, [0; 3]).is_empty());
    }
}
