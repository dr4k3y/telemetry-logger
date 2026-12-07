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
