//! Turning a [`Widget`] and current values into a [`DisplayList`].
//!
//! The builder is pure: the same widget, values, unit, edit flag and phase
//! give an equal list. Values are rounded to what can be seen before layout
//! (text to its decimals, bar fills to whole pixels, graph points to half
//! pixels, shift lights to the number lit), so a change too small to see
//! gives an equal list and the caller can skip the redraw.

use std::cell::RefCell;

use crate::color::{Rgb, Rgba};
use crate::draw::{DisplayList, DrawOp, PxRect, Values};
use crate::format::{format_value, quantise};
use crate::source::Source;
use crate::widget::{
    Align, Element, ElementKind, GraphLine, Orientation, Threshold, URect, Widget,
};

/// Colour of the frame drawn around a widget in edit mode.
pub const EDIT_OUTLINE: Rgb = Rgb(0xff, 0xc8, 0x3a);
/// Colour of graph grid lines.
pub const GRID: Rgba = Rgba(0xff, 0xff, 0xff, 0x30);
/// Width of the edit frame in design units.
const OUTLINE_UNITS: f32 = 2.0;
/// Share of its cell a shift light fills, so neighbours do not touch.
const LIGHT_FILL: f32 = 0.8;
/// Graph grid lines, as fractions of the height from the top.
const GRID_AT: [f32; 3] = [0.25, 0.5, 0.75];
/// Segments of the steering wheel rim.
const RIM_SEGMENTS: usize = 48;
/// Allowed lock-to-lock rotation of a steering wheel, in degrees.
const LOCK_RANGE: (f32, f32) = (90.0, 1440.0);
/// Lock used when the element's own default is not a number.
const FALLBACK_LOCK: f32 = 540.0;
/// Steering wheel angle step, in degrees; a smaller change is not drawn.
const ANGLE_STEP: f32 = 0.5;
/// Where the wheel spokes point, in degrees clockwise from the top.
const SPOKES: [f32; 3] = [90.0, 180.0, 270.0];
/// Most spare point buffers kept per thread between builds.
const SPARE_BUFFERS: usize = 16;

thread_local! {
    /// Point buffers of earlier polylines, reused by [`graph`].
    static SPARE: RefCell<Vec<Vec<(f32, f32)>>> = const { RefCell::new(Vec::new()) };
}

/// An empty point buffer, a spare one when there is any.
fn take_buffer() -> Vec<(f32, f32)> {
    SPARE.with_borrow_mut(Vec::pop).unwrap_or_default()
}

/// Keep `buf` for a later [`take_buffer`].
fn give_buffer(mut buf: Vec<(f32, f32)>) {
    buf.clear();
    if buf.capacity() > 0 {
        SPARE.with_borrow_mut(|spare| {
            if spare.len() < SPARE_BUFFERS {
                spare.push(buf);
            }
        });
    }
}

/// Build the display list of `w`.
///
/// - `unit` is pixels per design unit (overlay scale times DPI / 96); the
///   list is `w.size * unit` pixels, rounded.
/// - `edit` adds a frame in [`EDIT_OUTLINE`] around the widget, on top of
///   the elements.
/// - `phase` is the blink state of shift lights at `flash_pct`: all lights
///   show the last colour when `true`, all are off when `false`.
///
/// Elements are drawn in order over the widget background. Element rects
/// are snapped to whole pixels; elements with no area are skipped. An
/// invalid `unit` or a widget without area gives an empty list of size 0.
pub fn build(w: &Widget, v: &dyn Values, unit: f32, edit: bool, phase: bool) -> DisplayList {
    let mut list = DisplayList::default();
    build_into(w, v, unit, edit, phase, &mut list);
    list
}

/// [`build`] into `out`, replacing what it held. The allocation of
/// `out.ops` is reused, so a caller that keeps its lists does not allocate
/// the op list per frame. Graph point buffers of the old ops are kept for
/// the next build; texts still allocate.
pub fn build_into(
    w: &Widget,
    v: &dyn Values,
    unit: f32,
    edit: bool,
    phase: bool,
    out: &mut DisplayList,
) {
    let list = out;
    list.width = 0;
    list.height = 0;
    for op in list.ops.drain(..) {
        if let DrawOp::Polyline { points, .. } = op {
            give_buffer(points);
        }
    }
    if !(unit.is_finite() && unit > 0.0) {
        return;
    }
    let (width, height) = (snap(w.size.w * unit), snap(w.size.h * unit));
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    list.width = width as i32;
    list.height = height as i32;
    let ops = &mut list.ops;
    ops.push(DrawOp::Rect {
        r: PxRect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
        },
        color: w.background,
        radius: finite_or_zero(w.radius * unit).max(0.0),
    });
    for e in &w.elements {
        element(ops, e, v, unit, phase);
    }
    if edit {
        let b = snap(OUTLINE_UNITS * unit).max(1.0);
        let color = Rgba::from(EDIT_OUTLINE);
        for (x, y, w, h) in [
            (0.0, 0.0, width, b),
            (0.0, height - b, width, b),
            (0.0, 0.0, b, height),
            (width - b, 0.0, b, height),
        ] {
            ops.push(DrawOp::Rect {
                r: PxRect { x, y, w, h },
                color,
                radius: 0.0,
            });
        }
    }
}

/// The ops of one element.
fn element(ops: &mut Vec<DrawOp>, e: &Element, v: &dyn Values, unit: f32, phase: bool) {
    let r = px_rect(&e.rect, unit);
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    match &e.kind {
        ElementKind::Label {
            text,
            px,
            bold,
            color,
            align,
        } => ops.push(text_op(r, text.clone(), *px * unit, *bold, *color, *align)),
        ElementKind::Value {
            source,
            format,
            px,
            bold,
            align,
            color,
            thresholds,
        } => {
            let value = v.get(source);
            let shown = quantise(value, format);
            let color = shown.map_or(*color, |q| threshold_color(thresholds, q as f32, *color));
            let text = format_value(value, format);
            ops.push(text_op(r, text, *px * unit, *bold, color, *align));
        }
        ElementKind::Bar {
            source,
            min,
            max,
            orientation,
            color,
            background,
            thresholds,
        } => {
            let value = v.get(source);
            let color = threshold_color_opt(thresholds, value, *color);
            bar(
                ops,
                r,
                value,
                (*min, *max),
                *orientation,
                color,
                *background,
            );
        }
        ElementKind::Graph {
            sources,
            min,
            max,
            grid,
            ..
        } => graph(ops, r, v, sources, (*min, *max), *grid, unit),
        ElementKind::ShiftLights { .. } => {
            if let Some((lights, source, max_source)) = Lights::of(&e.kind) {
                let pct = percent(v, source, max_source);
                shift_lights(ops, r, pct, &lights, phase);
            }
        }
        ElementKind::SteeringWheel { .. } => {
            if let Some(wheel) = Wheel::of(&e.kind, v, unit) {
                steering_wheel(ops, r, &wheel);
            }
        }
    }
}

fn text_op(r: PxRect, text: String, px: f32, bold: bool, color: Rgb, align: Align) -> DrawOp {
    DrawOp::Text {
        r,
        text,
        px: finite_or_zero(px).max(0.0),
        bold,
        color: color.into(),
        align,
    }
}

/// Background, then the fill from the left (horizontal) or from the bottom
/// (vertical), rounded to whole pixels.
fn bar(
    ops: &mut Vec<DrawOp>,
    r: PxRect,
    value: Option<f32>,
    range: (f32, f32),
    orientation: Orientation,
    color: Rgb,
    background: Rgb,
) {
    ops.push(DrawOp::Rect {
        r,
        color: background.into(),
        radius: 0.0,
    });
    let Some(f) = value.and_then(|x| fraction(x, range)) else {
        return;
    };
    let fill = match orientation {
        Orientation::Horizontal => {
            let len = (r.w * f).round();
            PxRect { w: len, ..r }
        }
        Orientation::Vertical => {
            let len = (r.h * f).round();
            PxRect {
                y: r.y + r.h - len,
                h: len,
                ..r
            }
        }
    };
    if fill.w > 0.0 && fill.h > 0.0 {
        ops.push(DrawOp::Rect {
            r: fill,
            color: color.into(),
            radius: 0.0,
        });
    }
}

/// Optional grid lines, then one polyline per line source: samples spread
/// over the width (oldest left), values mapped from `range` (clamped) to
/// the height, points on half pixels. A missing sample (NaN, infinite)
/// breaks the line; parts and sources with fewer than two points are
/// skipped.
///
/// A history of more than two samples per pixel column is reduced to the
/// lowest and highest sample of each column, in time order, plus the first
/// and last sample of every unbroken part. Shorter histories are drawn
/// as they are.
fn graph(
    ops: &mut Vec<DrawOp>,
    r: PxRect,
    v: &dyn Values,
    lines: &[GraphLine],
    range: (f32, f32),
    grid: bool,
    unit: f32,
) {
    if grid {
        grid_lines(ops, r, unit);
    }
    for line in lines {
        let samples = v.history(&line.source);
        let width = finite_or_zero(line.width * unit);
        if samples.len() < 2 || width <= 0.0 {
            continue;
        }
        let color = Rgba::from(line.color);
        let step = r.w / (samples.len() - 1) as f32;
        let columns = r.w.ceil().max(1.0) as usize;
        // The point of sample `i`, `None` when it is missing.
        let point = |i: usize| {
            fraction(samples[i], range)
                .map(|f| (half(r.x + step * i as f32), half(r.y + r.h * (1.0 - f))))
        };
        let mut points = take_buffer();
        let mut flush = |points: &mut Vec<(f32, f32)>| {
            if points.len() >= 2 {
                let line = std::mem::replace(points, take_buffer());
                ops.push(DrawOp::Polyline {
                    points: line,
                    color,
                    width,
                });
            }
            points.clear();
        };
        if samples.len() > 2 * columns {
            decimated_points(samples, range, step, columns, |kept| match kept {
                Some(k) => points.extend(point(k)),
                None => flush(&mut points),
            });
        } else {
            for i in 0..samples.len() {
                match point(i) {
                    Some(p) => points.push(p),
                    None => flush(&mut points),
                }
            }
        }
        flush(&mut points);
        give_buffer(points);
    }
}

/// The horizontal grid lines of a graph.
fn grid_lines(ops: &mut Vec<DrawOp>, r: PxRect, unit: f32) {
    let thick = unit.round().max(1.0);
    for f in GRID_AT {
        ops.push(DrawOp::Rect {
            r: PxRect {
                y: (r.y + r.h * f).round(),
                h: thick,
                ..r
            },
            color: GRID,
            radius: 0.0,
        });
    }
}

/// Reduces a long history to the lowest and highest sample of each pixel
/// column, plus the ends of every unbroken part. Calls `visit(Some(index))`
/// for each kept sample in time order and `visit(None)` at each break.
fn decimated_points(
    samples: &[f32],
    range: (f32, f32),
    step: f32,
    columns: usize,
    mut visit: impl FnMut(Option<usize>),
) {
    let column = |i: usize| ((step * i as f32) as usize).min(columns - 1);
    // True at the start of an unbroken part.
    let mut fresh = true;
    let mut i = 0;
    while i < samples.len() {
        let Some(first) = fraction(samples[i], range) else {
            visit(None);
            fresh = true;
            i += 1;
            continue;
        };
        // The valid samples of one column from `i` on.
        let col = column(i);
        let (mut lo, mut hi) = ((first, i), (first, i));
        let mut j = i + 1;
        while j < samples.len() && column(j) == col {
            let Some(f) = fraction(samples[j], range) else {
                break;
            };
            if f < lo.0 {
                lo = (f, j);
            }
            if f > hi.0 {
                hi = (f, j);
            }
            j += 1;
        }
        // Lowest and highest, plus the ends of the unbroken part.
        let mut keep = [lo.1, hi.1, usize::MAX, usize::MAX];
        if fresh {
            keep[2] = i;
        }
        if j == samples.len() || fraction(samples[j], range).is_none() {
            keep[3] = j - 1;
        }
        keep.sort_unstable();
        let mut prev = usize::MAX;
        for k in keep {
            if k != usize::MAX && k != prev {
                visit(Some(k));
                prev = k;
            }
        }
        fresh = false;
        i = j;
    }
}

/// Settings of a row of shift lights.
struct Lights<'a> {
    count: usize,
    first_pct: f32,
    last_pct: f32,
    flash_pct: f32,
    colors: &'a [Rgb],
    off: Rgb,
}

impl<'a> Lights<'a> {
    /// The settings of a shift lights element, with its sources.
    fn of(kind: &'a ElementKind) -> Option<(Self, &'a Source, Option<&'a Source>)> {
        let ElementKind::ShiftLights {
            source,
            max_source,
            count,
            first_pct,
            last_pct,
            flash_pct,
            colors,
            off,
        } = kind
        else {
            return None;
        };
        let lights = Lights {
            count: usize::from(*count),
            first_pct: *first_pct,
            last_pct: *last_pct,
            flash_pct: *flash_pct,
            colors,
            off: *off,
        };
        Some((lights, source, max_source.as_ref()))
    }
}

/// `count` circles evenly spaced over the width, each in a cell of
/// `width / count`. The diameter is `min(height, width / count)` times
/// [`LIGHT_FILL`], so flat rects get small round lights rather than
/// stretched ones. Light `i` is lit from `first_pct + (last_pct -
/// first_pct) * i / (count - 1)` on, in the colour stop of its position.
/// From `flash_pct` on all lights blink with `phase`.
fn shift_lights(ops: &mut Vec<DrawOp>, r: PxRect, pct: Option<f32>, l: &Lights, phase: bool) {
    if l.count == 0 {
        return;
    }
    let cell = r.w / l.count as f32;
    let radius = half(r.h.min(cell) * LIGHT_FILL / 2.0);
    let cy = half(r.y + r.h / 2.0);
    let last = l.colors.last().copied().unwrap_or(Rgb::WHITE);
    let flash = pct.is_some_and(|p| p >= l.flash_pct);
    for i in 0..l.count {
        let color = if flash {
            if phase { last } else { l.off }
        } else if pct.is_some_and(|p| p >= light_pct(l, i)) {
            stop(l.colors, i, l.count)
        } else {
            l.off
        };
        ops.push(DrawOp::Circle {
            c: (half(r.x + cell * (i as f32 + 0.5)), cy),
            radius,
            color: color.into(),
        });
    }
}

/// Settings of a steering wheel in pixels and degrees.
struct Wheel {
    /// Rotation in degrees, clockwise on screen.
    angle: f32,
    rim_width: f32,
    color: Rgb,
    marker: Rgb,
}

impl Wheel {
    /// The wheel of a steering wheel element at the current values.
    fn of(kind: &ElementKind, v: &dyn Values, unit: f32) -> Option<Self> {
        let ElementKind::SteeringWheel {
            source,
            lock_source,
            lock_deg,
            color,
            marker,
            rim_width,
        } = kind
        else {
            return None;
        };
        let lock = lock_source
            .as_ref()
            .and_then(|s| v.get(s))
            .filter(|l| l.is_finite() && *l > 0.0)
            .unwrap_or(*lock_deg);
        Some(Wheel {
            angle: wheel_angle(v.get(source), lock),
            rim_width: finite_or_zero(*rim_width * unit).max(0.0),
            color: *color,
            marker: *marker,
        })
    }
}

/// The wheel rotation for `steer` (-1..1, clamped; missing means 0) and a
/// lock-to-lock rotation of `lock` degrees: `steer * lock / 2`, rounded to
/// [`ANGLE_STEP`]. The lock is clamped to [`LOCK_RANGE`].
fn wheel_angle(steer: Option<f32>, lock: f32) -> f32 {
    let lock = if lock.is_finite() {
        lock
    } else {
        FALLBACK_LOCK
    };
    let lock = lock.clamp(LOCK_RANGE.0, LOCK_RANGE.1);
    let steer = steer.filter(|s| s.is_finite()).unwrap_or(0.0);
    let deg = steer.clamp(-1.0, 1.0) * lock / 2.0;
    (deg / ANGLE_STEP).round() * ANGLE_STEP
}

/// A wheel in the middle of `r`, as wide as the smaller side: a closed rim
/// ([`RIM_SEGMENTS`] segments, the first point repeated at the end), then
/// spokes to the left, right and bottom, a hub and a short mark across the
/// rim at the top. Spokes and mark are turned by `angle`. Nothing is drawn
/// when the rim would be a pixel or less.
fn steering_wheel(ops: &mut Vec<DrawOp>, r: PxRect, wheel: &Wheel) {
    let radius = r.w.min(r.h) / 2.0 - wheel.rim_width / 2.0;
    if radius <= 1.0 {
        return;
    }
    let centre = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    // A point `dist` from the centre, `deg` clockwise from the top (screen
    // y grows downwards).
    let at = |deg: f32, dist: f32| {
        let (sin, cos) = deg.to_radians().sin_cos();
        (centre.0 + dist * sin, centre.1 - dist * cos)
    };
    let color = Rgba::from(wheel.color);
    let rim: Vec<(f32, f32)> = (0..=RIM_SEGMENTS)
        .map(|i| {
            at(
                360.0 * (i % RIM_SEGMENTS) as f32 / RIM_SEGMENTS as f32,
                radius,
            )
        })
        .collect();
    ops.push(DrawOp::Polyline {
        points: rim,
        color,
        width: wheel.rim_width,
    });
    for spoke in SPOKES {
        ops.push(DrawOp::Polyline {
            points: vec![centre, at(spoke + wheel.angle, radius)],
            color,
            width: wheel.rim_width * 0.75,
        });
    }
    ops.push(DrawOp::Circle {
        c: centre,
        radius: radius * 0.18,
        color,
    });
    ops.push(DrawOp::Polyline {
        points: vec![at(wheel.angle, radius * 0.75), at(wheel.angle, radius)],
        color: wheel.marker.into(),
        width: wheel.rim_width * 1.5,
    });
}

/// The percentage from which light `i` is lit.
fn light_pct(l: &Lights, i: usize) -> f32 {
    if l.count <= 1 {
        return l.first_pct;
    }
    l.first_pct + (l.last_pct - l.first_pct) * i as f32 / (l.count - 1) as f32
}

/// The gradient stop for light `i` of `count`: the stops split the row into
/// equal segments, without blending.
fn stop(colors: &[Rgb], i: usize, count: usize) -> Rgb {
    if colors.is_empty() {
        return Rgb::WHITE;
    }
    colors[(i * colors.len() / count).min(colors.len() - 1)]
}

/// `source / max_source * 100`, or `source` itself without `max_source`.
/// `None` when a value is missing, the maximum is not positive or the
/// result is not finite.
fn percent(v: &dyn Values, source: &Source, max_source: Option<&Source>) -> Option<f32> {
    let s = v.get(source)?;
    let pct = match max_source {
        None => s,
        Some(m) => {
            let m = v.get(m)?;
            if m.is_nan() || m <= 0.0 {
                return None;
            }
            s / m * 100.0
        }
    };
    pct.is_finite().then_some(pct)
}

/// Where `x` is between `min` and `max`, clamped to 0..1. `None` for a
/// non-finite value or an empty or non-finite range.
fn fraction(x: f32, (min, max): (f32, f32)) -> Option<f32> {
    let span = max - min;
    if !x.is_finite() || !span.is_finite() || span == 0.0 || !min.is_finite() {
        return None;
    }
    Some(((x - min) / span).clamp(0.0, 1.0))
}

/// Colour of the last threshold with `at <= value`, else `base`.
fn threshold_color(thresholds: &[Threshold], value: f32, base: Rgb) -> Rgb {
    thresholds
        .iter()
        .rev()
        .find(|t| t.at <= value)
        .map_or(base, |t| t.color)
}

fn threshold_color_opt(thresholds: &[Threshold], value: Option<f32>, base: Rgb) -> Rgb {
    match value {
        Some(x) if x.is_finite() => threshold_color(thresholds, x, base),
        _ => base,
    }
}

/// `r` in pixels with every edge on a whole pixel.
fn px_rect(r: &URect, unit: f32) -> PxRect {
    let (x0, y0) = (snap(r.x * unit), snap(r.y * unit));
    let (x1, y1) = (snap((r.x + r.w) * unit), snap((r.y + r.h) * unit));
    PxRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

/// Rounded to a whole pixel; non-finite values become 0.
fn snap(v: f32) -> f32 {
    finite_or_zero(v.round())
}

/// Rounded to half a pixel; non-finite values become 0.
fn half(v: f32) -> f32 {
    finite_or_zero((v * 2.0).round() / 2.0)
}

fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[cfg(test)]
mod tests;
