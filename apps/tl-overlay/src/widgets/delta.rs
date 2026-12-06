//! The time delta widget: a big `+0.42` / `−1.37`, an optional bar, and a
//! line with the reference, the predicted time and the result at the finish.

use tl_live::DeltaView;
use tl_settings::overlay_config::DeltaOverlay;
use tl_settings::overlay_config::delta_layout::{BAR_GAP, BAR_H, INFO_H, MAIN_H, PAD};
use tl_widgets::{Align, DisplayList, DrawOp, PxRect, Rgb, format_delta, format_time};

use super::{BACKGROUND, BEST, DIM, EDIT, GAIN, LOSS, TEXT};

/// Deltas smaller than this are shown white (neither gaining nor losing).
const NEUTRAL_S: f64 = 0.005;

/// What the widget shows; compared with the previous frame to redraw only
/// on change.
#[derive(Debug, Clone, PartialEq)]
pub struct DeltaFrame {
    pub width: i32,
    pub height: i32,
    /// Pixels per design unit (overlay scale times monitor DPI).
    pub unit: f32,
    pub main: String,
    pub main_color: Rgb,
    /// Bar fill from -1 (full gain) to +1 (full loss), if shown.
    pub bar: Option<f64>,
    /// Small line under the delta, if shown.
    pub info: Option<(String, Rgb)>,
    pub edit: bool,
}

fn color_of(d: f64) -> Rgb {
    if d <= -NEUTRAL_S {
        GAIN
    } else if d >= NEUTRAL_S {
        LOSS
    } else {
        TEXT
    }
}

/// Size in pixels of the widget with the settings `cfg` and `unit` pixels
/// per design unit: the size of [`frame`], known without building it.
pub fn size_px(cfg: &DeltaOverlay, unit: f32) -> (i32, i32) {
    // The same size in edit mode, so the overlay stays where it was placed.
    let (width, height) = cfg.size_units();
    (
        (width * unit).round() as i32,
        (height * unit).round() as i32,
    )
}

/// Describe the widget for `view` with the settings `cfg`; `unit` is pixels
/// per design unit, `edit` draws the frame for placing it.
pub fn frame(view: &DeltaView, cfg: &DeltaOverlay, unit: f32, edit: bool) -> DeltaFrame {
    let (width, height) = size_px(cfg, unit);
    let show_info = cfg.shows_info();

    let finished = view.final_delta.filter(|_| cfg.show_final);
    let shown = match (finished, view.final_delta) {
        (Some(f), _) => Some(f),
        // The result is not wanted: nothing until the next run moves.
        (None, Some(_)) => None,
        (None, None) => view.delta,
    };
    let (main, main_color) = match shown {
        Some(d) if finished.is_some() && view.new_best => (format_delta(d), BEST),
        Some(d) => (format_delta(d), color_of(d)),
        None if view.new_best && cfg.show_final => ("BEST".into(), BEST),
        None => ("--.--".into(), DIM),
    };
    let bar = cfg
        .show_bar
        .then(|| shown.map_or(0.0, |d| (d / cfg.bar_range_s.max(0.01)).clamp(-1.0, 1.0)));

    let info = if edit && show_info {
        Some((
            "drag \u{b7} Ctrl+wheel: size \u{b7} Enter".to_string(),
            EDIT,
        ))
    } else if show_info {
        let mut parts: Vec<String> = Vec::new();
        if finished.is_some() {
            parts.push(if view.new_best { "new best" } else { "final" }.into());
        }
        if cfg.show_reference {
            match view.reference {
                Some((t, src)) => parts.push(format!("ref {} ({})", format_time(t), src.label())),
                None => parts.push("no reference yet".into()),
            }
        }
        if cfg.show_predicted
            && finished.is_none()
            && let Some(p) = view.predicted
        {
            parts.push(format!("pred {}", format_time(p)));
        }
        // Nothing to say yet (e.g. no reference and the reference is not
        // shown): no line rather than an empty one.
        (!parts.is_empty()).then(|| (parts.join("   "), DIM))
    } else {
        None
    };

    DeltaFrame {
        width,
        height,
        unit,
        main,
        main_color,
        bar,
        info,
        edit,
    }
}

/// Colour of the bar's empty part.
const BAR_BACK: Rgb = Rgb(0x2a, 0x2d, 0x33);

/// The drawing of `f` (of the frame's size) into `out`, replacing what it
/// held and reusing its allocation. Run by [`super::paint_list`]; the
/// caller then finishes the canvas with the radius [`corner_px`].
pub fn display_list_into(f: &DeltaFrame, out: &mut DisplayList) {
    let u = |v: f32| (v * f.unit).round() as i32;
    let (w, h) = (f.width, f.height);
    out.width = w;
    out.height = h;
    let ops = &mut out.ops;
    ops.clear();
    ops.push(rect(0, 0, w, h, BACKGROUND));
    if f.edit {
        let b = u(2.0).max(1);
        ops.push(rect(0, 0, w, b, EDIT));
        ops.push(rect(0, h - b, w, b, EDIT));
        ops.push(rect(0, 0, b, h, EDIT));
        ops.push(rect(w - b, 0, b, h, EDIT));
    }
    let pad = u(PAD);
    let mut y = pad;
    ops.push(text(
        (pad, y, w - 2 * pad, u(MAIN_H)),
        &f.main,
        u(40.0),
        true,
        f.main_color,
    ));
    y += u(MAIN_H);
    if let Some(v) = f.bar {
        y += u(BAR_GAP);
        let (bx, bw, bh) = (pad, w - 2 * pad, u(BAR_H));
        ops.push(rect(bx, y, bw, bh, BAR_BACK));
        let mid = bx + bw / 2;
        let len = (f64::from(bw / 2) * v.abs()).round() as i32;
        // An empty fill draws nothing, so it is left out.
        if len > 0 {
            ops.push(if v < 0.0 {
                rect(mid - len, y, len, bh, GAIN)
            } else {
                rect(mid, y, len, bh, LOSS)
            });
        }
        let line = u(1.0).max(1);
        ops.push(rect(mid - line / 2, y - u(2.0), line, bh + u(4.0), TEXT));
        y += bh;
    }
    if let Some((info, color)) = &f.info {
        ops.push(text(
            (pad, y, w - 2 * pad, u(INFO_H)),
            info,
            u(13.0),
            false,
            *color,
        ));
    }
}

/// Radius of the rounded corners in pixels, for `Canvas::finish`.
pub fn corner_px(f: &DeltaFrame) -> i32 {
    (8.0 * f.unit).round() as i32
}

/// An opaque rectangle on whole pixels.
fn rect(x: i32, y: i32, w: i32, h: i32, color: Rgb) -> DrawOp {
    DrawOp::Rect {
        r: px_rect(x, y, w, h),
        color: color.into(),
        radius: 0.0,
    }
}

/// A centred line of text in the rectangle `(x, y, w, h)`.
fn text(r: (i32, i32, i32, i32), text: &str, px: i32, bold: bool, color: Rgb) -> DrawOp {
    DrawOp::Text {
        r: px_rect(r.0, r.1, r.2, r.3),
        text: text.to_string(),
        px: px as f32,
        bold,
        color: color.into(),
        align: Align::Center,
    }
}

fn px_rect(x: i32, y: i32, w: i32, h: i32) -> PxRect {
    PxRect {
        x: x as f32,
        y: y as f32,
        w: w as f32,
        h: h as f32,
    }
}

#[cfg(test)]
mod tests {
    use tl_live::RefSource;

    use super::*;

    fn display_list(f: &DeltaFrame) -> DisplayList {
        let mut out = DisplayList::default();
        display_list_into(f, &mut out);
        out
    }

    fn view(delta: Option<f64>) -> DeltaView {
        DeltaView {
            delta,
            predicted: delta.map(|d| 200.0 + d),
            reference: Some((200.0, RefSource::File)),
            final_delta: None,
            new_best: false,
        }
    }

    #[test]
    fn deltas_are_signed_and_coloured() {
        assert_eq!(format_delta(0.4249), "+0.42");
        assert_eq!(format_delta(-1.371), "\u{2212}1.37");
        assert_eq!(format_delta(-75.0), "\u{2212}1:15.000");
        let cfg = DeltaOverlay::default();
        let f = frame(&view(Some(-0.5)), &cfg, 1.0, false);
        assert_eq!(f.main_color, GAIN);
        assert_eq!(f.bar, Some(-0.25));
        let (info, _) = f.info.unwrap();
        assert!(info.contains("ref 3:20.000 (file)"), "{info}");
        assert!(info.contains("pred 3:19.500"), "{info}");
        assert_eq!(frame(&view(Some(3.0)), &cfg, 1.0, false).bar, Some(1.0));
        assert_eq!(frame(&view(None), &cfg, 1.0, false).main, "--.--");
    }

    #[test]
    fn size_follows_the_shown_parts_and_scale() {
        let mut cfg = DeltaOverlay::default();
        let full = frame(&view(Some(0.1)), &cfg, 1.0, false);
        cfg.show_bar = false;
        cfg.show_reference = false;
        cfg.show_predicted = false;
        cfg.show_final = false;
        let bare = frame(&view(Some(0.1)), &cfg, 1.0, false);
        assert!(bare.height < full.height);
        assert!(bare.info.is_none() && bare.bar.is_none());
        let big = frame(&view(Some(0.1)), &cfg, 2.0, false);
        assert_eq!(big.width, 2 * bare.width);
    }

    #[test]
    fn no_empty_info_line() {
        let nothing = DeltaView {
            delta: None,
            predicted: None,
            reference: None,
            final_delta: None,
            new_best: false,
        };
        let cfg = DeltaOverlay {
            show_reference: false,
            ..DeltaOverlay::default()
        };
        let f = frame(&nothing, &cfg, 1.0, false);
        assert_eq!(f.info, None);
        // The size stays the same, so the overlay does not jump.
        let shown = frame(&nothing, &DeltaOverlay::default(), 1.0, false);
        assert_eq!((f.width, f.height), (shown.width, shown.height));
    }

    #[test]
    fn result_at_the_finish() {
        let cfg = DeltaOverlay::default();
        let mut v = view(Some(-0.8));
        v.final_delta = Some(-0.8);
        v.new_best = true;
        let f = frame(&v, &cfg, 1.0, false);
        assert_eq!(f.main_color, BEST);
        assert!(f.info.unwrap().0.starts_with("new best"));
        // The first finished run has no reference to compare with.
        let first = DeltaView {
            delta: None,
            predicted: None,
            reference: Some((200.0, RefSource::Session)),
            final_delta: None,
            new_best: true,
        };
        assert_eq!(frame(&first, &cfg, 1.0, false).main, "BEST");
        // Without the result, nothing is shown until the next run.
        let off = DeltaOverlay {
            show_final: false,
            ..cfg
        };
        assert_eq!(frame(&v, &off, 1.0, false).main, "--.--");
    }

    #[test]
    fn size_is_known_before_the_frame() {
        let mut cfg = DeltaOverlay::default();
        for unit in [1.0, 1.25, 1.5, 2.0, 0.85] {
            for (bar, reference) in [(true, true), (false, true), (true, false), (false, false)] {
                cfg.show_bar = bar;
                cfg.show_reference = reference;
                cfg.show_predicted = reference;
                cfg.show_final = reference;
                for edit in [false, true] {
                    let f = frame(&view(Some(0.3)), &cfg, unit, edit);
                    assert_eq!(size_px(&cfg, unit), (f.width, f.height));
                }
            }
        }
    }

    /// The overlay's sample view (`app::sample_view`).
    fn sample() -> DeltaView {
        DeltaView {
            delta: Some(-0.42),
            predicted: Some(199.99),
            reference: Some((200.41, RefSource::Session)),
            final_delta: None,
            new_best: false,
        }
    }

    #[test]
    fn display_list_follows_the_layout() {
        use tl_settings::overlay_config::delta_layout::WIDTH;

        let cfg = DeltaOverlay::default();
        let f = frame(&sample(), &cfg, 1.0, false);
        let list = display_list(&f);
        let r = |x: f32, y: f32, w: f32, h: f32| PxRect { x, y, w, h };
        let rect = |r: PxRect, c: Rgb| DrawOp::Rect {
            r,
            color: c.into(),
            radius: 0.0,
        };
        let text = |r: PxRect, t: &str, px: f32, bold: bool, c: Rgb| DrawOp::Text {
            r,
            text: t.into(),
            px,
            bold,
            color: c.into(),
            align: Align::Center,
        };
        let inner = WIDTH - 2.0 * PAD;
        let bar_y = PAD + MAIN_H + BAR_GAP;
        let mid = PAD + inner / 2.0;
        // -0.42 s of a 2 s range fills 21 % of the half bar.
        let len = (inner / 2.0 * 0.21).round();
        let height = bar_y + BAR_H + INFO_H + PAD;
        assert_eq!((list.width, list.height), (f.width, f.height));
        assert_eq!((list.width, list.height), (WIDTH as i32, height as i32));
        assert_eq!(
            list.ops,
            vec![
                rect(r(0.0, 0.0, WIDTH, height), BACKGROUND),
                text(r(PAD, PAD, inner, MAIN_H), "\u{2212}0.42", 40.0, true, GAIN),
                rect(r(PAD, bar_y, inner, BAR_H), BAR_BACK),
                rect(r(mid - len, bar_y, len, BAR_H), GAIN),
                rect(r(mid, bar_y - 2.0, 1.0, BAR_H + 4.0), TEXT),
                text(
                    r(PAD, bar_y + BAR_H, inner, INFO_H),
                    "ref 3:20.410 (session)   pred 3:19.990",
                    13.0,
                    false,
                    DIM
                ),
            ]
        );
        assert_eq!(corner_px(&f), 8);
    }

    #[test]
    fn display_list_scales_and_shows_the_edit_frame() {
        let cfg = DeltaOverlay::default();
        let f = frame(&sample(), &cfg, 1.5, true);
        let list = display_list(&f);
        assert_eq!(corner_px(&f), 12);
        // Background, then the edit frame 3 px wide.
        let edges: Vec<PxRect> = list.ops[1..5]
            .iter()
            .map(|op| match op {
                DrawOp::Rect { r, color, .. } => {
                    assert_eq!(*color, EDIT.into());
                    *r
                }
                other => panic!("{other:?}"),
            })
            .collect();
        let (w, h) = (f.width as f32, f.height as f32);
        assert_eq!(
            edges[0],
            PxRect {
                x: 0.0,
                y: 0.0,
                w,
                h: 3.0
            }
        );
        assert_eq!(
            edges[3],
            PxRect {
                x: w - 3.0,
                y: 0.0,
                w: 3.0,
                h
            }
        );
        // Everything on whole pixels, as the old painting was.
        for op in &list.ops {
            let r = match op {
                DrawOp::Rect { r, .. } | DrawOp::Text { r, .. } => r,
                other => panic!("{other:?}"),
            };
            assert!([r.x, r.y, r.w, r.h].iter().all(|v| v.fract() == 0.0));
        }
        let main = list.ops.iter().find_map(|op| match op {
            DrawOp::Text { text, px, .. } if *px == 60.0 => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(main, Some("\u{2212}0.42"));
    }
}
