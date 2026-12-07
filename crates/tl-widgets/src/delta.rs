//! The time delta widget as a display list: a big `+0.42` / `−1.37`, an
//! optional bar, and a line with the reference, the predicted time and the
//! result at the finish.
//!
//! Pure and game-neutral. [`frame`] describes what is shown (compared with
//! the previous frame to redraw only on change) and [`display_list_into`]
//! turns it into drawing operations. The overlay paints them with GDI and
//! the viewer's Overlays tab with egui. What the widget shows and how it is
//! laid out come in as [`DeltaValues`] and [`DeltaLook`]; the apps build them
//! from `tl-live` and `tl-settings`.

use serde::{Deserialize, Serialize};

use crate::{Align, DisplayList, DrawOp, EDIT_OUTLINE, PxRect, Rgb, format_delta, format_time};

/// Layout of the delta widget in design units (pixels at 100 % scale on a
/// 96 DPI monitor). Shared by the overlay and the viewer's placement preview.
pub mod layout {
    pub const WIDTH: f32 = 250.0;
    pub const PAD: f32 = 8.0;
    pub const MAIN_H: f32 = 44.0;
    pub const BAR_GAP: f32 = 4.0;
    pub const BAR_H: f32 = 10.0;
    pub const INFO_H: f32 = 20.0;
}

use layout::{BAR_GAP, BAR_H, INFO_H, MAIN_H, PAD};

// Colours of the widget.
const BACKGROUND: Rgb = Rgb(0x14, 0x16, 0x1a);
const TEXT: Rgb = Rgb(0xf0, 0xf0, 0xf0);
const DIM: Rgb = Rgb(0x9a, 0x9e, 0xa6);
const GAIN: Rgb = Rgb(0x3c, 0xc8, 0x6e);
const LOSS: Rgb = Rgb(0xe8, 0x4a, 0x5f);
const BEST: Rgb = Rgb(0xc0, 0x6c, 0xff);
const EDIT: Rgb = EDIT_OUTLINE;

/// Deltas smaller than this are shown white (neither gaining nor losing).
const NEUTRAL_S: f64 = 0.005;

/// What the delta is measured against. Whatever is chosen, a faster run of
/// the current session takes over as the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefSource {
    /// The best run of the current session.
    #[default]
    Session,
    /// The fastest run of a chosen recording (if it is of the same stage).
    File,
    /// The fastest run of the stage among the recordings in the folder.
    Folder,
}

impl RefSource {
    /// The short name shown next to the reference time.
    pub fn label(self) -> &'static str {
        match self {
            RefSource::Session => "session",
            RefSource::File => "file",
            RefSource::Folder => "folder",
        }
    }
}

/// Which parts of the widget are shown (the display settings of the delta
/// overlay, without its placement).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeltaLook {
    pub show_bar: bool,
    /// The bar runs from -`bar_range_s` to +`bar_range_s`.
    pub bar_range_s: f64,
    /// Reference time and where it comes from.
    pub show_reference: bool,
    /// Reference time plus the current delta.
    pub show_predicted: bool,
    /// Result after the finish line, until the next run is under way.
    pub show_final: bool,
}

impl Default for DeltaLook {
    fn default() -> Self {
        Self {
            show_bar: true,
            bar_range_s: 2.0,
            show_reference: true,
            show_predicted: true,
            show_final: true,
        }
    }
}

impl DeltaLook {
    /// Whether the small line under the delta is shown.
    pub fn shows_info(&self) -> bool {
        self.show_reference || self.show_predicted || self.show_final
    }

    /// Size of the widget in design units ([`layout`]).
    pub fn size_units(&self) -> (f32, f32) {
        let mut h = PAD * 2.0 + MAIN_H;
        if self.show_bar {
            h += BAR_GAP + BAR_H;
        }
        if self.shows_info() {
            h += INFO_H;
        }
        (layout::WIDTH, h)
    }
}

/// What the widget is told about the run.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeltaValues {
    /// Time lost (+) or gained (-) against the reference at the current spot.
    pub delta: Option<f64>,
    /// Reference time plus the current delta.
    pub predicted: Option<f64>,
    /// Time of the reference and a short name of where it comes from (such
    /// as `session` or `file`).
    pub reference: Option<(f64, &'static str)>,
    /// Result of the last completed run against the reference it was driven
    /// against (shown until the next run is under way).
    pub final_delta: Option<f64>,
    /// The last completed run became the new reference.
    pub new_best: bool,
}

impl DeltaValues {
    /// Values for placing the widget, testing it and previews.
    pub const SAMPLE: Self = Self {
        delta: Some(-0.42),
        predicted: Some(199.99),
        reference: Some((200.41, "session")),
        final_delta: None,
        new_best: false,
    };
}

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

/// Size in pixels of the widget with the settings `look` and `unit` pixels
/// per design unit: the size of [`frame`], known without building it.
pub fn size_px(look: &DeltaLook, unit: f32) -> (i32, i32) {
    // The same size in edit mode, so the overlay stays where it was placed.
    let (width, height) = look.size_units();
    (
        (width * unit).round() as i32,
        (height * unit).round() as i32,
    )
}

/// Describe the widget for `values` with the settings `look`; `unit` is
/// pixels per design unit, `edit` draws the frame for placing it.
pub fn frame(values: &DeltaValues, look: &DeltaLook, unit: f32, edit: bool) -> DeltaFrame {
    let (width, height) = size_px(look, unit);
    let show_info = look.shows_info();

    let finished = values.final_delta.filter(|_| look.show_final);
    let shown = match (finished, values.final_delta) {
        (Some(f), _) => Some(f),
        // The result is not wanted: nothing until the next run moves.
        (None, Some(_)) => None,
        (None, None) => values.delta,
    };
    let (main, main_color) = match shown {
        Some(d) if finished.is_some() && values.new_best => (format_delta(d), BEST),
        Some(d) => (format_delta(d), color_of(d)),
        None if values.new_best && look.show_final => ("BEST".into(), BEST),
        None => ("--.--".into(), DIM),
    };
    let bar = look
        .show_bar
        .then(|| shown.map_or(0.0, |d| (d / look.bar_range_s.max(0.01)).clamp(-1.0, 1.0)));

    let info = if edit && show_info {
        Some((
            "drag \u{b7} Ctrl+wheel: size \u{b7} Enter".to_string(),
            EDIT,
        ))
    } else if show_info {
        let mut parts: Vec<String> = Vec::new();
        if finished.is_some() {
            parts.push(if values.new_best { "new best" } else { "final" }.into());
        }
        if look.show_reference {
            match values.reference {
                Some((t, src)) => parts.push(format!("ref {} ({src})", format_time(t))),
                None => parts.push("no reference yet".into()),
            }
        }
        if look.show_predicted
            && finished.is_none()
            && let Some(p) = values.predicted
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
/// held and reusing its allocation. The caller then finishes the canvas with
/// the radius [`corner_px`].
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
    use super::layout::WIDTH;
    use super::*;

    fn display_list(f: &DeltaFrame) -> DisplayList {
        let mut out = DisplayList::default();
        display_list_into(f, &mut out);
        out
    }

    fn values(delta: Option<f64>) -> DeltaValues {
        DeltaValues {
            delta,
            predicted: delta.map(|d| 200.0 + d),
            reference: Some((200.0, "file")),
            final_delta: None,
            new_best: false,
        }
    }

    #[test]
    fn deltas_are_signed_and_coloured() {
        assert_eq!(format_delta(0.4249), "+0.42");
        assert_eq!(format_delta(-1.371), "\u{2212}1.37");
        assert_eq!(format_delta(-75.0), "\u{2212}1:15.000");
        let look = DeltaLook::default();
        let f = frame(&values(Some(-0.5)), &look, 1.0, false);
        assert_eq!(f.main_color, GAIN);
        assert_eq!(f.bar, Some(-0.25));
        let (info, _) = f.info.unwrap();
        assert!(info.contains("ref 3:20.000 (file)"), "{info}");
        assert!(info.contains("pred 3:19.500"), "{info}");
        assert_eq!(frame(&values(Some(3.0)), &look, 1.0, false).bar, Some(1.0));
        assert_eq!(frame(&values(None), &look, 1.0, false).main, "--.--");
    }

    #[test]
    fn size_follows_the_shown_parts_and_scale() {
        let mut look = DeltaLook::default();
        let full = frame(&values(Some(0.1)), &look, 1.0, false);
        look.show_bar = false;
        look.show_reference = false;
        look.show_predicted = false;
        look.show_final = false;
        let bare = frame(&values(Some(0.1)), &look, 1.0, false);
        assert!(bare.height < full.height);
        assert!(bare.info.is_none() && bare.bar.is_none());
        let big = frame(&values(Some(0.1)), &look, 2.0, false);
        assert_eq!(big.width, 2 * bare.width);
    }

    #[test]
    fn no_empty_info_line() {
        let nothing = DeltaValues::default();
        let look = DeltaLook {
            show_reference: false,
            ..DeltaLook::default()
        };
        let f = frame(&nothing, &look, 1.0, false);
        assert_eq!(f.info, None);
        // The size stays the same, so the overlay does not jump.
        let shown = frame(&nothing, &DeltaLook::default(), 1.0, false);
        assert_eq!((f.width, f.height), (shown.width, shown.height));
    }

    #[test]
    fn result_at_the_finish() {
        let look = DeltaLook::default();
        let mut v = values(Some(-0.8));
        v.final_delta = Some(-0.8);
        v.new_best = true;
        let f = frame(&v, &look, 1.0, false);
        assert_eq!(f.main_color, BEST);
        assert!(f.info.unwrap().0.starts_with("new best"));
        // The first finished run has no reference to compare with.
        let first = DeltaValues {
            reference: Some((200.0, "session")),
            new_best: true,
            ..DeltaValues::default()
        };
        assert_eq!(frame(&first, &look, 1.0, false).main, "BEST");
        // Without the result, nothing is shown until the next run.
        let off = DeltaLook {
            show_final: false,
            ..look
        };
        assert_eq!(frame(&v, &off, 1.0, false).main, "--.--");
    }

    #[test]
    fn size_is_known_before_the_frame() {
        let mut look = DeltaLook::default();
        for unit in [1.0, 1.25, 1.5, 2.0, 0.85] {
            for (bar, reference) in [(true, true), (false, true), (true, false), (false, false)] {
                look.show_bar = bar;
                look.show_reference = reference;
                look.show_predicted = reference;
                look.show_final = reference;
                for edit in [false, true] {
                    let f = frame(&values(Some(0.3)), &look, unit, edit);
                    assert_eq!(size_px(&look, unit), (f.width, f.height));
                }
            }
        }
    }

    #[test]
    fn display_list_follows_the_layout() {
        let look = DeltaLook::default();
        let f = frame(&DeltaValues::SAMPLE, &look, 1.0, false);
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
        let look = DeltaLook::default();
        let f = frame(&DeltaValues::SAMPLE, &look, 1.5, true);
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
