//! The GDI canvas: a 32-bit memory bitmap with rectangles and text, plus
//! software anti-aliased shapes written straight into the bitmap.

use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CLR_INVALID,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DC_BRUSH, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, FF_SWISS, FW_BOLD, FW_NORMAL, FillRect, GdiFlush, GetCurrentObject,
    GetStockObject, HBITMAP, HDC, HFONT, HGDIOBJ, OBJ_FONT, OUT_DEFAULT_PRECIS, SYSTEM_FONT,
    SelectObject, SetBkMode, SetDCBrushColor, SetTextColor, TRANSPARENT,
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
    /// Created fonts by (pixel height, bold), oldest first; at most
    /// [`MAX_FONTS`].
    fonts: Vec<((i32, bool), HFONT)>,
    /// Coverage scratch for [`Canvas::polyline`], reused between calls.
    coverage: Vec<f32>,
    /// UTF-16 scratch for [`Canvas::text`], reused between calls.
    utf16: Vec<u16>,
}

/// The most fonts a canvas keeps; the oldest is deleted to make room.
const MAX_FONTS: usize = 16;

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
            coverage: Vec::new(),
            utf16: Vec::new(),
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
            right: x.saturating_add(w),
            bottom: y.saturating_add(h),
        };
        // SAFETY: valid DC and a pointer to a local RECT. The DC brush is a
        // stock object: it is never deleted, and its colour is the one set
        // on this DC by SetDCBrushColor.
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            if brush.is_null() || SetDCBrushColor(self.dc, color.colorref()) == CLR_INVALID {
                return;
            }
            FillRect(self.dc, &r, brush);
        }
    }

    /// The colour of the pixel at `x, y` (`None` outside the canvas). Drawing
    /// is flushed first. Alpha is not part of the result.
    pub fn pixel(&mut self, x: i32, y: i32) -> Option<Rgb> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let px = self.pixels();
        Some(Rgb(px[i + 2], px[i + 1], px[i]))
    }

    /// Fill a rounded rectangle with anti-aliased edges, blending `color`
    /// with `alpha` (0..1) over what is there. `radius` is clamped to half
    /// the shorter side. Parts outside the canvas are clipped.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Rgb,
        alpha: f32,
    ) {
        if ![x, y, w, h, radius, alpha].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
            return;
        }
        let alpha = alpha.clamp(0.0, 1.0);
        let r = radius.clamp(0.0, w.min(h) / 2.0);
        let Some((x0, y0, x1, y1)) = self.clip_box(x, y, x + w, y + h, 1.0) else {
            return;
        };
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        // Half size of the box spanned by the corner circle centres.
        let (ex, ey) = (w / 2.0 - r, h / 2.0 - r);
        let stride = self.width as usize;
        let px = self.pixels();
        for py in y0..y1 {
            for pxl in x0..x1 {
                let qx = (pxl as f32 + 0.5 - cx).abs() - ex;
                let qy = (py as f32 + 0.5 - cy).abs() - ey;
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                blend(
                    px,
                    (py as usize * stride + pxl as usize) * 4,
                    color,
                    alpha * cov,
                );
            }
        }
    }

    /// Draw a line through `points`, `width` pixels across, with
    /// anti-aliased edges. Where segments overlap a pixel keeps the highest
    /// coverage, so joints are not blended twice. Needs two points.
    pub fn polyline(&mut self, points: &[(f32, f32)], width: f32, color: Rgb, alpha: f32) {
        if points.len() < 2 || !width.is_finite() || width <= 0.0 || !alpha.is_finite() {
            return;
        }
        if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return;
        }
        let alpha = alpha.clamp(0.0, 1.0);
        let half = width / 2.0;
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(px, py) in points {
            minx = minx.min(px);
            miny = miny.min(py);
            maxx = maxx.max(px);
            maxy = maxy.max(py);
        }
        let Some((x0, y0, x1, y1)) = self.clip_box(minx, miny, maxx, maxy, half + 1.0) else {
            return;
        };
        let bw = (x1 - x0) as usize;
        let mut cover = std::mem::take(&mut self.coverage);
        cover.clear();
        cover.resize(bw * (y1 - y0) as usize, 0.0);
        // Lines thinner than a pixel get fainter instead of vanishing.
        let thin = width.min(1.0);
        for seg in points.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let Some((sx0, sy0, sx1, sy1)) = self.clip_box(
                a.0.min(b.0),
                a.1.min(b.1),
                a.0.max(b.0),
                a.1.max(b.1),
                half + 1.0,
            ) else {
                continue;
            };
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            for py in sy0..sy1 {
                for pxl in sx0..sx1 {
                    let (qx, qy) = (pxl as f32 + 0.5 - a.0, py as f32 + 0.5 - a.1);
                    let t = if len2 > 0.0 {
                        ((qx * dx + qy * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let d = (qx - t * dx).hypot(qy - t * dy);
                    let cov = (half + 0.5 - d).clamp(0.0, 1.0) * thin;
                    let c = &mut cover[(py - y0) as usize * bw + (pxl - x0) as usize];
                    *c = c.max(cov);
                }
            }
        }
        let stride = self.width as usize;
        let px = self.pixels();
        for py in y0..y1 {
            for pxl in x0..x1 {
                let cov = cover[(py - y0) as usize * bw + (pxl - x0) as usize];
                blend(
                    px,
                    (py as usize * stride + pxl as usize) * 4,
                    color,
                    alpha * cov,
                );
            }
        }
        self.coverage = cover;
    }

    /// Fill an anti-aliased circle centred at `cx, cy`.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgb, alpha: f32) {
        if ![cx, cy, radius, alpha].iter().all(|v| v.is_finite()) || radius <= 0.0 {
            return;
        }
        let alpha = alpha.clamp(0.0, 1.0);
        let Some((x0, y0, x1, y1)) =
            self.clip_box(cx - radius, cy - radius, cx + radius, cy + radius, 1.0)
        else {
            return;
        };
        let stride = self.width as usize;
        let px = self.pixels();
        for py in y0..y1 {
            for pxl in x0..x1 {
                let d = (pxl as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
                blend(
                    px,
                    (py as usize * stride + pxl as usize) * 4,
                    color,
                    alpha * cov,
                );
            }
        }
    }

    /// The pixel bytes (BGRA) after pending GDI drawing is finished.
    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: flush pending GDI drawing before touching the bits.
        unsafe { GdiFlush() };
        let len = self.width as usize * self.height as usize * 4;
        // SAFETY: the DIB section holds width * height 32-bit pixels and
        // lives as long as `self`, which is borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    /// The pixel box `(x0, y0, x1, y1)` (end exclusive) covering the area
    /// grown by `margin`, clipped to the canvas; `None` when it is empty.
    fn clip_box(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        margin: f32,
    ) -> Option<(i32, i32, i32, i32)> {
        let (w, h) = (self.width as f32, self.height as f32);
        let lo_x = (x0 - margin).floor().clamp(0.0, w) as i32;
        let lo_y = (y0 - margin).floor().clamp(0.0, h) as i32;
        let hi_x = (x1 + margin).ceil().clamp(0.0, w) as i32;
        let hi_y = (y1 + margin).ceil().clamp(0.0, h) as i32;
        (lo_x < hi_x && lo_y < hi_y).then_some((lo_x, lo_y, hi_x, hi_y))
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
        self.utf16.clear();
        self.utf16.extend(text.encode_utf16());
        let text = &self.utf16;
        let align = match style.align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        // SAFETY: valid DC and font; the text buffer is not empty, as `text`
        // was not (DrawTextW reads the first character even when the count
        // is 0, and an empty Vec may have a dangling pointer), and it is not
        // changed or freed during the call.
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
        if self.fonts.len() >= MAX_FONTS {
            let (_, old) = self.fonts.remove(0);
            // SAFETY: valid DC; `old` was created by this canvas and is
            // dropped from the cache, so it is deleted once. A font selected
            // into a DC must not be deleted, so it is swapped for a stock font
            // first when it is the current one.
            unsafe {
                if GetCurrentObject(self.dc, OBJ_FONT as u32) == old {
                    SelectObject(self.dc, GetStockObject(SYSTEM_FONT));
                }
                DeleteObject(old);
            }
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
        apply_alpha(px, w, h, opacity, radius);
    }
}

/// Set premultiplied alpha on the BGRA pixels `px` (`w` x `h`): every pixel
/// gets `opacity` (0..1) and the rounded corners fade out. Only pixels in
/// the corner squares need the coverage maths; all others are a plain
/// multiply by the same alpha.
fn apply_alpha(px: &mut [u8], w: usize, h: usize, opacity: f32, radius: i32) {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    let r = radius.max(0) as f32;
    let (wf, hf) = (w as f32, h as f32);
    for y in 0..h {
        let yc = y as f32 + 0.5;
        // Rows outside the top and bottom corner bands have no corners.
        let band = r > 0.0 && (yc < r || yc > hf - r);
        for (x, p) in px[y * w * 4..(y + 1) * w * 4]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let xc = x as f32 + 0.5;
            let alpha = if band && (xc < r || xc > wf - r) {
                (a as f32 * corner_coverage(xc, yc, wf, hf, r)).round() as u32
            } else {
                a
            };
            if alpha != 255 {
                // BGRA, premultiplied.
                for c in &mut p[..3] {
                    *c = (u32::from(*c) * alpha / 255) as u8;
                }
            }
            p[3] = alpha as u8;
        }
    }
}

/// Blend `color` with weight `a` (0..1) over the BGRA pixel at byte `i`.
/// The alpha byte is left alone; [`Canvas::finish`] sets it.
fn blend(px: &mut [u8], i: usize, color: Rgb, a: f32) {
    if a <= 0.0 {
        return;
    }
    for (dst, src) in px[i..i + 3].iter_mut().zip([color.2, color.1, color.0]) {
        let d = f32::from(*dst);
        *dst = (d + (f32::from(src) - d) * a).round() as u8;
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

    /// The algorithm before the corner squares were special-cased.
    fn apply_alpha_reference(px: &mut [u8], w: usize, h: usize, opacity: f32, radius: i32) {
        let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let r = radius.max(0) as f32;
        for y in 0..h {
            for x in 0..w {
                let inside = corner_coverage(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, r);
                let alpha = (a as f32 * inside).round() as u32;
                let p = &mut px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                for c in &mut p[..3] {
                    *c = (u32::from(*c) * alpha / 255) as u8;
                }
                p[3] = alpha as u8;
            }
        }
    }

    #[test]
    fn apply_alpha_matches_the_reference() {
        let sizes = [
            (1, 1),
            (2, 7),
            (7, 2),
            (40, 20),
            (33, 33),
            (100, 37),
            (64, 128),
        ];
        let radii = [-3, 0, 1, 4, 8, 10, 16, 19, 50];
        let opacities = [-0.5, 0.0, 0.003, 0.25, 0.5, 0.731, 0.999, 1.0, 2.0];
        for (w, h) in sizes {
            let src: Vec<u8> = (0..w * h * 4).map(|i| (i * 37 + i / 3) as u8).collect();
            for radius in radii {
                for opacity in opacities {
                    let (mut new, mut old) = (src.clone(), src.clone());
                    apply_alpha(&mut new, w, h, opacity, radius);
                    apply_alpha_reference(&mut old, w, h, opacity, radius);
                    assert_eq!(new, old, "{w}x{h} radius {radius} opacity {opacity}");
                }
            }
        }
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

    fn bg_canvas(w: i32, h: i32) -> Canvas {
        let mut c = Canvas::new(w, h).unwrap();
        c.fill_rect(0, 0, w, h, Rgb(0, 0, 0));
        c
    }

    const RED: Rgb = Rgb(200, 0, 0);
    const BLACK: Rgb = Rgb(0, 0, 0);

    #[test]
    fn round_rect_corner_and_centre() {
        let mut c = bg_canvas(30, 30);
        c.fill_round_rect(5.0, 5.0, 20.0, 20.0, 8.0, RED, 1.0);
        assert_eq!(c.pixel(15, 15), Some(RED));
        let corner = c.pixel(5, 5).unwrap();
        assert!(corner.0 < 20, "corner is mostly background: {corner:?}");
        assert_eq!(c.pixel(2, 15), Some(BLACK));
        assert_eq!(c.pixel(5, 15), Some(RED));
    }

    #[test]
    fn plain_rect_edges_are_exact() {
        let mut c = bg_canvas(10, 10);
        c.fill_round_rect(2.0, 2.0, 4.0, 4.0, 0.0, RED, 1.0);
        assert_eq!(c.pixel(2, 2), Some(RED));
        assert_eq!(c.pixel(5, 5), Some(RED));
        assert_eq!(c.pixel(6, 5), Some(BLACK));
        assert_eq!(c.pixel(1, 2), Some(BLACK));
    }

    #[test]
    fn horizontal_polyline() {
        let mut c = bg_canvas(30, 20);
        c.polyline(&[(2.0, 10.0), (28.0, 10.0)], 2.0, RED, 1.0);
        assert_eq!(c.pixel(15, 9), Some(RED));
        assert_eq!(c.pixel(15, 10), Some(RED));
        assert_eq!(c.pixel(15, 13), Some(BLACK));
        assert_eq!(c.pixel(15, 6), Some(BLACK));
    }

    #[test]
    fn polyline_joint_is_not_blended_twice() {
        let mut c = bg_canvas(30, 30);
        c.polyline(&[(2.0, 15.0), (15.0, 15.0), (28.0, 15.0)], 4.0, RED, 0.5);
        assert_eq!(c.pixel(15, 15), Some(Rgb(100, 0, 0)));
        assert_eq!(c.pixel(8, 15), Some(Rgb(100, 0, 0)));
    }

    #[test]
    fn circle_centre_and_outside() {
        let mut c = bg_canvas(30, 30);
        c.fill_circle(15.0, 15.0, 6.0, RED, 1.0);
        assert_eq!(c.pixel(15, 15), Some(RED));
        assert_eq!(c.pixel(15, 23), Some(BLACK));
        assert_eq!(c.pixel(2, 2), Some(BLACK));
    }

    #[test]
    fn alpha_blends_half_way() {
        let mut c = Canvas::new(10, 10).unwrap();
        c.fill_rect(0, 0, 10, 10, Rgb(100, 100, 100));
        c.fill_round_rect(0.0, 0.0, 10.0, 10.0, 0.0, Rgb(200, 0, 0), 0.5);
        assert_eq!(c.pixel(5, 5), Some(Rgb(150, 50, 50)));
        c.fill_round_rect(0.0, 0.0, 10.0, 10.0, 0.0, Rgb(0, 0, 255), 0.0);
        assert_eq!(c.pixel(5, 5), Some(Rgb(150, 50, 50)));
    }

    #[test]
    fn drawing_outside_the_canvas_is_clipped() {
        let mut c = bg_canvas(20, 20);
        c.fill_round_rect(-50.0, -50.0, 200.0, 200.0, 10.0, RED, 1.0);
        assert_eq!(c.pixel(10, 10), Some(RED));
        c.fill_round_rect(100.0, 100.0, 10.0, 10.0, 2.0, RED, 1.0);
        c.fill_circle(-30.0, 500.0, 8.0, RED, 1.0);
        c.fill_circle(10.0, 10.0, 1e30, RED, 1.0);
        c.fill_circle(f32::NAN, 1.0, 3.0, RED, 1.0);
        c.polyline(&[(-1e9, -1e9), (1e9, 1e9)], 3.0, RED, 1.0);
        c.polyline(&[(f32::INFINITY, 0.0), (1.0, 1.0)], 3.0, RED, 1.0);
        c.polyline(&[(5.0, 5.0)], 3.0, RED, 1.0);
        c.polyline(&[(100.0, 100.0), (200.0, 100.0)], 3.0, RED, 1.0);
        assert_eq!(c.pixel(-1, 0), None);
        assert_eq!(c.pixel(20, 0), None);
    }

    #[test]
    fn fill_rect_near_the_integer_limit_does_not_overflow() {
        let mut c = bg_canvas(10, 10);
        c.fill_rect(i32::MAX - 1, i32::MAX - 1, 10, 10, RED);
        c.fill_rect(2, 2, i32::MAX, i32::MAX, RED);
        assert_eq!(c.pixel(1, 1), Some(BLACK));
        assert_eq!(c.pixel(9, 9), Some(RED));
    }

    #[test]
    fn font_cache_is_capped() {
        let mut c = Canvas::new(40, 20).unwrap();
        for px in 1..=40 {
            c.text(
                Rect::from_size(0, 0, 40, 20),
                "x",
                TextStyle {
                    px,
                    bold: px % 2 == 0,
                    color: Rgb(255, 255, 255),
                    align: Align::Left,
                },
            );
            assert!(c.fonts.len() <= MAX_FONTS);
        }
        assert_eq!(c.fonts.len(), MAX_FONTS);
        assert_eq!(c.fonts.last().unwrap().0, (40, true), "newest is kept");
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
