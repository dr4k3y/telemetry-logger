//! Placement maths: design units to pixels, and fractions of a monitor to
//! screen positions (and back). Re-exported by [`super`].

use super::clamp_or;

/// Pixels per design unit at `scale` on a monitor with `dpi`.
pub fn unit_px(scale: f32, dpi: u32) -> f32 {
    scale * dpi as f32 / 96.0
}

/// Size in pixels of a widget of `units` (design units) at `scale` on a
/// monitor with `dpi`.
pub fn size_px(units: (f32, f32), scale: f32, dpi: u32) -> (i32, i32) {
    let unit = unit_px(scale, dpi);
    (
        (units.0 * unit).round() as i32,
        (units.1 * unit).round() as i32,
    )
}

/// Screen area `(left, top, width, height)` in pixels.
pub type Area = (i32, i32, i32, i32);

/// Top-left corner of an overlay of `size` placed at the fractions `(x, y)`
/// of `area`: always fully inside it (when it fits).
pub fn place(area: Area, size: (i32, i32), x: f64, y: f64) -> (i32, i32) {
    let room = |total: i32, len: i32| f64::from((total - len).max(0));
    let (x, y) = (clamp_or(x, 0.0..=1.0, 0.5), clamp_or(y, 0.0..=1.0, 0.5));
    (
        area.0 + (x * room(area.2, size.0)).round() as i32,
        area.1 + (y * room(area.3, size.1)).round() as i32,
    )
}

/// Fractions for an overlay of `size` whose top-left corner is at `pos`
/// (the inverse of [`place`], clamped to the area).
pub fn fractions(area: Area, size: (i32, i32), pos: (i32, i32)) -> (f64, f64) {
    let frac = |start: i32, total: i32, len: i32, p: i32| {
        let room = total - len;
        if room <= 0 {
            0.5
        } else {
            (f64::from(p - start) / f64::from(room)).clamp(0.0, 1.0)
        }
    };
    (
        frac(area.0, area.2, size.0, pos.0),
        frac(area.1, area.3, size.1, pos.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_keeps_the_overlay_on_screen() {
        let area = (1920, 0, 2560, 1440);
        assert_eq!(place(area, (200, 100), 0.0, 0.0), (1920, 0));
        assert_eq!(place(area, (200, 100), 1.0, 1.0), (1920 + 2360, 1340));
        assert_eq!(place(area, (200, 100), 0.5, 0.5), (1920 + 1180, 670));
        assert_eq!(place(area, (200, 100), 7.0, f64::NAN), (1920 + 2360, 670));
        // Larger than the screen: pinned to the corner.
        assert_eq!(place((0, 0, 100, 100), (300, 300), 0.7, 0.7), (0, 0));
        // Round trip, also after a change of resolution.
        let (x, y) = fractions(area, (200, 100), (1920 + 590, 335));
        assert!((x - 0.25).abs() < 1e-9 && (y - 0.25).abs() < 1e-9);
        assert_eq!(place((0, 0, 1280, 720), (200, 100), x, y), (270, 155));
        assert_eq!(fractions(area, (200, 100), (0, -50)), (0.0, 0.0));
    }

    #[test]
    fn units_and_sizes_follow_scale_and_dpi() {
        assert_eq!(unit_px(1.0, 96), 1.0);
        assert_eq!(unit_px(2.0, 144), 3.0);
        assert_eq!(size_px((250.0, 80.0), 1.0, 96), (250, 80));
        assert_eq!(size_px((250.0, 80.0), 2.0, 144), (750, 240));
        // Rounded to the nearest pixel.
        assert_eq!(size_px((10.0, 10.0), 1.75, 96), (18, 18));
    }
}
