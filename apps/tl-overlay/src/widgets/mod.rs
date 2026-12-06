//! Overlay widgets. Each one turns what is known into a [`Frame`]-like
//! description (pure, compared to skip redrawing when nothing changed) and
//! paints it into a canvas of its own window. A new overlay is a new module
//! here plus its section in `tl_settings::overlay_config`.

pub mod delta;

use tl_widgets::{DisplayList, DrawOp, PxRect};
use tl_win::overlay::{Align, Canvas, Rect, Rgb, TextStyle};

/// Colours shared by the widgets.
pub const BACKGROUND: Rgb = Rgb(0x14, 0x16, 0x1a);
pub const TEXT: Rgb = Rgb(0xf0, 0xf0, 0xf0);
pub const DIM: Rgb = Rgb(0x9a, 0x9e, 0xa6);
pub const GAIN: Rgb = Rgb(0x3c, 0xc8, 0x6e);
pub const LOSS: Rgb = Rgb(0xe8, 0x4a, 0x5f);
pub const BEST: Rgb = Rgb(0xc0, 0x6c, 0xff);
pub const EDIT: Rgb = Rgb(0xff, 0xc8, 0x3a);

/// Format a time in seconds as `m:ss.fff` (`h:mm:ss.fff` from an hour).
pub fn format_time(s: f64) -> String {
    if !s.is_finite() || s < 0.0 {
        return "--:--.---".into();
    }
    let ms = (s * 1000.0).round() as u64;
    let (h, m, sec, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}.{ms:03}")
    } else {
        format!("{m}:{sec:02}.{ms:03}")
    }
}

/// Run the ops of `list` in order on `canvas`. The caller finishes the
/// canvas with [`Canvas::finish`].
///
/// The alpha of text colours is ignored: GDI text is always opaque. Shapes
/// blend with the alpha of their colour.
// Not called until the delta widget is ported to display lists.
#[allow(dead_code)]
pub fn paint_list(list: &DisplayList, canvas: &mut Canvas) {
    for op in &list.ops {
        match op {
            DrawOp::Rect { r, color, radius } => {
                let rgb = Rgb(color.0, color.1, color.2);
                if *radius == 0.0 && color.3 == 255 && is_pixel_aligned(r) {
                    canvas.fill_rect(r.x as i32, r.y as i32, r.w as i32, r.h as i32, rgb);
                } else {
                    let a = f32::from(color.3) / 255.0;
                    canvas.fill_round_rect(r.x, r.y, r.w, r.h, *radius, rgb, a);
                }
            }
            DrawOp::Text {
                r,
                text,
                px,
                bold,
                color,
                align,
            } => {
                let rect = Rect {
                    left: r.x.round() as i32,
                    top: r.y.round() as i32,
                    right: (r.x + r.w).round() as i32,
                    bottom: (r.y + r.h).round() as i32,
                };
                let style = TextStyle {
                    px: px.round() as i32,
                    bold: *bold,
                    color: Rgb(color.0, color.1, color.2),
                    align: match align {
                        tl_widgets::Align::Left => Align::Left,
                        tl_widgets::Align::Center => Align::Center,
                        tl_widgets::Align::Right => Align::Right,
                    },
                };
                canvas.text(rect, text, style);
            }
            DrawOp::Polyline {
                points,
                color,
                width,
            } => {
                let a = f32::from(color.3) / 255.0;
                canvas.polyline(points, *width, Rgb(color.0, color.1, color.2), a);
            }
            DrawOp::Circle { c, radius, color } => {
                let a = f32::from(color.3) / 255.0;
                canvas.fill_circle(c.0, c.1, *radius, Rgb(color.0, color.1, color.2), a);
            }
        }
    }
}

/// Whether all four values of `r` are whole pixels (and in `i32` range).
#[allow(dead_code)]
fn is_pixel_aligned(r: &PxRect) -> bool {
    [r.x, r.y, r.w, r.h]
        .iter()
        .all(|v| v.fract() == 0.0 && v.abs() < 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_widgets::Rgba;

    #[test]
    fn paints_every_op_kind() {
        let rect = |x, y, w, h| PxRect { x, y, w, h };
        let list = DisplayList {
            width: 60,
            height: 40,
            ops: vec![
                DrawOp::Rect {
                    r: rect(0.0, 0.0, 60.0, 40.0),
                    color: Rgba(10, 20, 30, 255),
                    radius: 0.0,
                },
                DrawOp::Rect {
                    r: rect(2.5, 2.5, 10.0, 10.0),
                    color: Rgba(200, 0, 0, 255),
                    radius: 3.0,
                },
                DrawOp::Text {
                    r: rect(0.0, 20.0, 60.0, 20.0),
                    text: "1:23.456".into(),
                    px: 12.0,
                    bold: true,
                    color: Rgba(255, 255, 255, 128),
                    align: tl_widgets::Align::Center,
                },
                DrawOp::Polyline {
                    points: vec![(20.0, 6.0), (40.0, 6.0)],
                    color: Rgba(0, 200, 0, 255),
                    width: 2.0,
                },
                DrawOp::Circle {
                    c: (50.0, 8.0),
                    radius: 4.0,
                    color: Rgba(0, 0, 200, 255),
                },
            ],
        };
        let mut canvas = Canvas::new(60, 40).unwrap();
        paint_list(&list, &mut canvas);
        assert_eq!(canvas.pixel(30, 19), Some(Rgb(10, 20, 30)), "plain rect");
        assert_eq!(canvas.pixel(7, 7), Some(Rgb(200, 0, 0)), "round rect");
        assert_eq!(canvas.pixel(30, 6), Some(Rgb(0, 200, 0)), "polyline");
        assert_eq!(canvas.pixel(50, 8), Some(Rgb(0, 0, 200)), "circle");
        let text_drew = (0..60)
            .flat_map(|x| (20..40).map(move |y| (x, y)))
            .any(|(x, y)| canvas.pixel(x, y) != Some(Rgb(10, 20, 30)));
        assert!(text_drew, "text drew");
        canvas.finish(1.0, 0);
    }

    #[test]
    fn translucent_rect_blends() {
        let list = DisplayList {
            width: 10,
            height: 10,
            ops: vec![
                DrawOp::Rect {
                    r: PxRect {
                        x: 0.0,
                        y: 0.0,
                        w: 10.0,
                        h: 10.0,
                    },
                    color: Rgba(100, 100, 100, 255),
                    radius: 0.0,
                },
                DrawOp::Rect {
                    r: PxRect {
                        x: 0.0,
                        y: 0.0,
                        w: 10.0,
                        h: 10.0,
                    },
                    color: Rgba(200, 0, 0, 128),
                    radius: 0.0,
                },
            ],
        };
        let mut canvas = Canvas::new(10, 10).unwrap();
        paint_list(&list, &mut canvas);
        let p = canvas.pixel(5, 5).unwrap();
        assert!(
            (149..=151).contains(&p.0) && (49..=51).contains(&p.1),
            "{p:?}"
        );
    }

    #[test]
    fn times() {
        assert_eq!(format_time(200.41), "3:20.410");
        assert_eq!(format_time(3723.5), "1:02:03.500");
        assert_eq!(format_time(f64::NAN), "--:--.---");
    }
}
