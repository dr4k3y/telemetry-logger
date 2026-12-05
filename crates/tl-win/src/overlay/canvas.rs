//! The GDI canvas: a 32-bit memory bitmap with rectangles and text.

use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_BOLD, FW_NORMAL, FillRect,
    GdiFlush, HBITMAP, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};

use super::{Rect, Rgb};
use crate::wide;

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// How [`Canvas::text`] draws a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStyle {
    pub px: i32,
    pub bold: bool,
    pub color: Rgb,
    pub align: Align,
}

/// A 32-bit memory bitmap drawn with GDI, with alpha set by [`Canvas::finish`].
pub struct Canvas {
    pub(super) dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub(super) width: i32,
    pub(super) height: i32,
    /// Created fonts by (pixel height, bold).
    fonts: Vec<((i32, bool), HFONT)>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> io::Result<Self> {
        let (width, height) = (width.max(1), height.max(1));
        // SAFETY: a memory DC compatible with the screen.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                // SAFETY: the remaining fields may be zero.
                ..unsafe { std::mem::zeroed() }
            },
            // SAFETY: no colour table for 32-bit bitmaps.
            ..unsafe { std::mem::zeroed() }
        };
        let mut bits = null_mut();
        // SAFETY: valid DC and header; `bits` receives the pixel pointer.
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: DC created above.
            unsafe { DeleteDC(dc) };
            return Err(e);
        }
        // SAFETY: valid DC and bitmap.
        let old = unsafe { SelectObject(dc, bitmap) };
        // SAFETY: valid DC.
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        Ok(Self {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            width,
            height,
            fonts: Vec::new(),
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        // SAFETY: valid DC; the brush is deleted right after use.
        unsafe {
            let brush = CreateSolidBrush(color.colorref());
            if brush.is_null() {
                return;
            }
            FillRect(self.dc, &r, brush);
            DeleteObject(brush);
        }
    }

    /// One line of text inside `rect`, vertically centred.
    pub fn text(&mut self, rect: Rect, text: &str, style: TextStyle) {
        if text.is_empty() {
            return;
        }
        let Some(font) = self.font(style.px, style.bold) else {
            return;
        };
        let mut r = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let align = match style.align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        // SAFETY: valid DC and font; the text buffer is not empty (DrawTextW
        // reads the first character even when the count is 0, and an empty
        // Vec has a dangling pointer) and outlives the call.
        unsafe {
            let prev = SelectObject(self.dc, font);
            SetTextColor(self.dc, style.color.colorref());
            DrawTextW(
                self.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align,
            );
            SelectObject(self.dc, prev);
        }
    }

    /// `None` if Windows could not create the font; it is not cached, so the
    /// caller skips the text.
    fn font(&mut self, px: i32, bold: bool) -> Option<HFONT> {
        if let Some((_, f)) = self.fonts.iter().find(|(k, _)| *k == (px, bold)) {
            return Some(*f);
        }
        let face = wide("Segoe UI");
        // SAFETY: NUL-terminated face name; plain font parameters.
        let f = unsafe {
            CreateFontW(
                -px.max(1),
                0,
                0,
                0,
                (if bold { FW_BOLD } else { FW_NORMAL }) as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(CLEARTYPE_QUALITY),
                u32::from(DEFAULT_PITCH | FF_SWISS),
                face.as_ptr(),
            )
        };
        if f.is_null() {
            return None;
        }
        self.fonts.push(((px, bold), f));
        Some(f)
    }

    /// Make the drawing translucent: every pixel gets `opacity` (0..1),
    /// pixels outside the rounded corners of `radius` become transparent.
    pub fn finish(&mut self, opacity: f32, radius: i32) {
        // SAFETY: flush pending GDI drawing before touching the bits.
        unsafe { GdiFlush() };
        let (w, h) = (self.width as usize, self.height as usize);
        // SAFETY: the DIB section holds w * h 32-bit pixels and lives as long as `self`.
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, w * h * 4) };
        let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let r = radius.max(0) as f32;
        for y in 0..h {
            for x in 0..w {
                let inside = corner_coverage(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, r);
                let alpha = (a as f32 * inside).round() as u32;
                let p = &mut px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                // BGRA, premultiplied.
                for c in &mut p[..3] {
                    *c = (u32::from(*c) * alpha / 255) as u8;
                }
                p[3] = alpha as u8;
            }
        }
    }
}

/// How much of the pixel centred at `(x, y)` lies inside a `w` x `h`
/// rectangle with corners rounded by `r` (anti-aliased, 0..1).
fn corner_coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if r <= 0.0 {
        return 1.0;
    }
    let cx = if x < r {
        r
    } else if x > w - r {
        w - r
    } else {
        return 1.0;
    };
    let cy = if y < r {
        r
    } else if y > h - r {
        h - r
    } else {
        return 1.0;
    };
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    (r - d + 0.5).clamp(0.0, 1.0)
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: objects created by this canvas, released once.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            for (_, f) in &self.fonts {
                DeleteObject(*f);
            }
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::monitors;

    #[test]
    fn rounded_corners() {
        assert_eq!(corner_coverage(0.5, 0.5, 100.0, 50.0, 0.0), 1.0);
        assert_eq!(corner_coverage(0.5, 0.5, 100.0, 50.0, 8.0), 0.0);
        assert_eq!(corner_coverage(50.0, 25.0, 100.0, 50.0, 8.0), 1.0);
        assert_eq!(corner_coverage(8.0, 0.5, 100.0, 50.0, 8.0), 1.0);
    }

    #[test]
    fn draws_into_the_canvas() {
        let mut c = Canvas::new(40, 20).unwrap();
        c.fill_rect(0, 0, 40, 20, Rgb(200, 100, 50));
        c.text(
            Rect::from_size(0, 0, 40, 20),
            "+0.42",
            TextStyle {
                px: 14,
                bold: true,
                color: Rgb(255, 255, 255),
                align: Align::Center,
            },
        );
        c.finish(0.5, 4);
        // SAFETY: 40 * 20 pixels.
        let px = unsafe { std::slice::from_raw_parts(c.bits, 40 * 20 * 4) };
        assert_eq!(px[3], 0, "corner is transparent");
        let mid = (10 * 40 + 2) * 4;
        assert_eq!(px[mid + 3], 128);
        assert!(monitors().iter().filter(|m| m.primary).count() <= 1);
    }

    #[test]
    fn empty_text_draws_nothing() {
        let mut c = Canvas::new(40, 20).unwrap();
        c.fill_rect(0, 0, 40, 20, Rgb(200, 100, 50));
        // SAFETY: flush GDI before reading the 40 * 20 pixels.
        let before = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(c.bits, 40 * 20 * 4).to_vec()
        };
        // Crashed inside DrawTextW before empty text was skipped.
        c.text(
            Rect::from_size(0, 0, 40, 20),
            "",
            TextStyle {
                px: 14,
                bold: false,
                color: Rgb(255, 255, 255),
                align: Align::Left,
            },
        );
        // SAFETY: as above.
        let after = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(c.bits, 40 * 20 * 4).to_vec()
        };
        assert_eq!(before, after);
    }
}
