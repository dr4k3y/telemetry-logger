//! The time delta widget: a big `+0.42` / `−1.37`, an optional bar, and a
//! line with the reference, the predicted time and the result at the finish.

use tl_live::DeltaView;
use tl_settings::overlay_config::DeltaOverlay;
use tl_settings::overlay_config::delta_layout::{BAR_GAP, BAR_H, INFO_H, MAIN_H, PAD};
use tl_win::overlay::{Align, Canvas, Rect, Rgb, TextStyle};

use super::{BACKGROUND, BEST, DIM, EDIT, GAIN, LOSS, TEXT, format_time};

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

/// `+0.42` or `−1.37` (with a real minus sign).
pub fn format_delta(d: f64) -> String {
    let sign = if d < 0.0 { '\u{2212}' } else { '+' };
    let a = d.abs();
    if a >= 60.0 {
        format!("{sign}{}", format_time(a))
    } else {
        format!("{sign}{a:.2}")
    }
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

/// Describe the widget for `view` with the settings `cfg`; `unit` is pixels
/// per design unit, `edit` draws the frame for placing it.
pub fn frame(view: &DeltaView, cfg: &DeltaOverlay, unit: f32, edit: bool) -> DeltaFrame {
    // The same size in edit mode, so the overlay stays where it was placed.
    let (width, height) = cfg.size_units();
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
        width: (width * unit).round() as i32,
        height: (height * unit).round() as i32,
        unit,
        main,
        main_color,
        bar,
        info,
        edit,
    }
}

/// Paint `f` into `canvas` (of the frame's size).
pub fn paint(f: &DeltaFrame, canvas: &mut Canvas, opacity: f32) {
    let u = |v: f32| (v * f.unit).round() as i32;
    let (w, h) = (f.width, f.height);
    canvas.fill_rect(0, 0, w, h, BACKGROUND);
    if f.edit {
        let b = u(2.0).max(1);
        canvas.fill_rect(0, 0, w, b, EDIT);
        canvas.fill_rect(0, h - b, w, b, EDIT);
        canvas.fill_rect(0, 0, b, h, EDIT);
        canvas.fill_rect(w - b, 0, b, h, EDIT);
    }
    let pad = u(PAD);
    let mut y = pad;
    canvas.text(
        Rect::from_size(pad, y, w - 2 * pad, u(MAIN_H)),
        &f.main,
        TextStyle {
            px: u(40.0),
            bold: true,
            color: f.main_color,
            align: Align::Center,
        },
    );
    y += u(MAIN_H);
    if let Some(v) = f.bar {
        y += u(BAR_GAP);
        let (bx, bw, bh) = (pad, w - 2 * pad, u(BAR_H));
        canvas.fill_rect(bx, y, bw, bh, Rgb(0x2a, 0x2d, 0x33));
        let mid = bx + bw / 2;
        let len = (f64::from(bw / 2) * v.abs()).round() as i32;
        let color = if v < 0.0 { GAIN } else { LOSS };
        if v < 0.0 {
            canvas.fill_rect(mid - len, y, len, bh, color);
        } else {
            canvas.fill_rect(mid, y, len, bh, color);
        }
        canvas.fill_rect(
            mid - u(1.0).max(1) / 2,
            y - u(2.0),
            u(1.0).max(1),
            bh + u(4.0),
            TEXT,
        );
        y += bh;
    }
    if let Some((text, color)) = &f.info {
        canvas.text(
            Rect::from_size(pad, y, w - 2 * pad, u(INFO_H)),
            text,
            TextStyle {
                px: u(13.0),
                bold: false,
                color: *color,
                align: Align::Center,
            },
        );
    }
    canvas.finish(opacity, u(8.0));
}

#[cfg(test)]
mod tests {
    use tl_live::RefSource;

    use super::*;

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
}
