//! Overlay windows for showing values over a game: a topmost, layered popup
//! that never takes the focus and lets mouse clicks through, drawn with GDI
//! into a memory bitmap ([`Canvas`]) and shown with per-pixel alpha.
//!
//! Works over games in windowed or borderless mode; nothing is injected
//! into the game, so exclusive fullscreen hides it. An edit mode
//! ([`OverlayWindow::set_interactive`]) makes the window draggable so the
//! user can place it anywhere.

use windows_sys::Win32::Foundation::{COLORREF, RECT};

mod canvas;
mod monitors;
mod window;

pub use canvas::{Align, Canvas, TextStyle};
pub use monitors::{Monitor, monitors, use_per_monitor_dpi};
pub use window::{OverlayWindow, WindowEvent};

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub(super) fn colorref(self) -> COLORREF {
        u32::from(self.0) | (u32::from(self.1) << 8) | (u32::from(self.2) << 16)
    }
}

/// A rectangle in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    /// The rectangle at `x, y` with size `w, h`.
    pub fn from_size(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_size_gives_the_width_and_height() {
        let r = Rect::from_size(3, -4, 100, 50);
        assert_eq!((r.left, r.top, r.right, r.bottom), (3, -4, 103, 46));
        assert_eq!((r.width(), r.height()), (100, 50));
    }
}
