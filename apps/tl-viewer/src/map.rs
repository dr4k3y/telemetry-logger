//! Track maps: the whole stage and a close-up that follows the plots.

use eframe::egui::{self, Color32};
use egui_plot::{Line, Plot, PlotBounds, PlotPoint, PlotPoints, PlotUi, Points, Text};
use tl_analysis::series::nearest_index;
use tl_analysis::{Corner, Run};

use crate::corners::CornerSet;
use crate::plots::delta_reference;
use crate::{Shown, XAxis, x_axis};

const MAP_HEIGHT: f32 = 340.0;
const MAP_MAX_POINTS: usize = 4000;
/// The close-up map draws the whole run in more detail (~1 m between points on a 12 km stage).
const ZOOM_MAP_MAX_POINTS: usize = 20_000;
/// Smallest area around the car shown by the close-up map.
const ZOOM_MAP_MIN_HALF_M: f64 = 25.0;

/// Plot position of a map position `[east, north]` (north up).
pub(crate) fn map_point(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

/// Map positions of a shown run, thinned to at most ~`max_points`.
fn track_points(s: &Shown<'_>, max_points: usize) -> Vec<[f64; 2]> {
    let positions = &s.open.rec.positions[s.run.pos.clone()];
    let step = positions.len().div_ceil(max_points).max(1);
    positions
        .iter()
        .step_by(step)
        .map(|&p| map_point(p))
        .collect()
}

/// Track seen from above, one line per run, with the cursor position. The
/// selected corner (index into the corner list) is highlighted.
pub(crate) fn map_plot(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    x: Option<f64>,
    corners: Option<&CornerSet>,
    selected: Option<usize>,
) {
    Plot::new("map")
        .height(MAP_HEIGHT)
        .data_aspect(1.0)
        .show_axes([false, false])
        .allow_scroll(false)
        .show(ui, |pu| {
            for s in runs {
                let pts = track_points(s, MAP_MAX_POINTS);
                pu.line(Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color));
                if let Some(p) = x.and_then(|x| car_position(s, axis, x)) {
                    pu.points(Points::new("", vec![p]).radius(5.0).color(s.color));
                }
            }
            if let Some(set) = corners
                && let Some(c) = selected.and_then(|i| set.list.get(i))
            {
                highlight_corner(pu, set, c);
                pu.text(corner_text(c));
            }
        });
}

/// The stretch of the reference path that belongs to corner `c`, in white.
fn highlight_corner(pu: &mut PlotUi<'_>, set: &CornerSet, c: &Corner) {
    let (dist, pos) = &*set.path;
    let pts: Vec<[f64; 2]> = dist
        .iter()
        .zip(pos)
        .filter(|(d, _)| (c.start..=c.end).contains(*d))
        .map(|(_, &p)| map_point(p))
        .collect();
    pu.line(
        Line::new("", PlotPoints::new(pts))
            .color(Color32::WHITE)
            .width(4.0),
    );
}

/// `T{n}` label at the apex of corner `c`.
fn corner_text(c: &Corner) -> Text {
    let at = PlotPoint::new(c.apex_pos[0], c.apex_pos[1]);
    Text::new("", at, format!("T{}", c.number))
}

/// Map position of `run`'s car at plot x `x`, interpolated between samples
/// so the car moves smoothly during playback.
pub(crate) fn car_position(s: &Shown<'_>, axis: XAxis, x: f64) -> Option<[f64; 2]> {
    let (rec, run) = (&s.open.rec, s.run);
    let frame_t = rec.frame_t.get(run.frames.clone())?;
    let t = lerp_at(x_axis(run, axis), frame_t, x)?;
    lerp_position(&rec.pos_t, &rec.positions, t)
}

/// Longest gap between two position samples that is interpolated (s).
/// Across longer gaps (a pause, a restart) the nearest sample is used.
const MAX_LERP_GAP_S: f64 = 0.5;

/// `ys` at `x`, linear between the samples of sorted `xs`, clamped to the
/// ends. `None` if there are no samples.
pub(crate) fn lerp_at(xs: &[f64], ys: &[f64], x: f64) -> Option<f64> {
    let n = xs.len().min(ys.len());
    if n == 0 {
        return None;
    }
    let i = xs[..n].partition_point(|&v| v < x);
    if i == 0 {
        return Some(ys[0]);
    }
    if i >= n {
        return Some(ys[n - 1]);
    }
    let (x0, x1) = (xs[i - 1], xs[i]);
    let a = if x1 > x0 { (x - x0) / (x1 - x0) } else { 1.0 };
    Some(ys[i - 1] + (ys[i] - ys[i - 1]) * a)
}

/// Map position at recording time `t`, linear between the position samples
/// around it (the nearest one across a gap over [`MAX_LERP_GAP_S`]).
pub(crate) fn lerp_position(pos_t: &[f64], positions: &[[f32; 2]], t: f64) -> Option<[f64; 2]> {
    let n = pos_t.len().min(positions.len());
    if n == 0 {
        return None;
    }
    let i = pos_t[..n].partition_point(|&v| v < t);
    if i == 0 || i >= n {
        return Some(map_point(positions[i.min(n - 1)]));
    }
    let (t0, t1) = (pos_t[i - 1], pos_t[i]);
    let (p0, p1) = (map_point(positions[i - 1]), map_point(positions[i]));
    if t1 - t0 > MAX_LERP_GAP_S || t1 <= t0 {
        return Some(if t - t0 <= t1 - t { p0 } else { p1 });
    }
    let a = (t - t0) / (t1 - t0);
    Some([p0[0] + (p1[0] - p0[0]) * a, p0[1] + (p1[1] - p0[1]) * a])
}

/// Stage distance (m) covered by the plot x range `lo..hi` of `run`.
pub(crate) fn view_width_m(run: &Run, axis: XAxis, lo: f64, hi: f64) -> Option<f64> {
    match axis {
        XAxis::Distance => Some(hi - lo),
        XAxis::Time => {
            let a = nearest_index(&run.x_time, lo)?;
            let b = nearest_index(&run.x_time, hi)?;
            Some(run.x_dist[b] - run.x_dist[a])
        }
    }
}

/// Close-up map that follows the plots: it shows as much road as the plots
/// show (the visible distance), always centred on the car of the run the
/// time delta is measured against (see [`delta_reference`]) at the cursor
/// (or at the middle of the visible range). Every corner gets a label; the
/// selected corner is highlighted.
pub(crate) fn zoom_map_plot(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    hover_x: Option<f64>,
    view_x: Option<(f64, f64)>,
    corners: Option<&CornerSet>,
    selected: Option<usize>,
) {
    let Some(reference) = delta_reference(runs).map(|i| &runs[i]) else {
        return;
    };
    let xs = x_axis(reference.run, axis);
    let (lo, hi) = view_x.unwrap_or((
        xs.first().copied().unwrap_or(0.0),
        xs.last().copied().unwrap_or(0.0),
    ));
    let x = hover_x.unwrap_or((lo + hi) / 2.0);
    let center = car_position(reference, axis, x);
    let half = view_width_m(reference.run, axis, lo, hi)
        .unwrap_or(1000.0)
        .max(2.0 * ZOOM_MAP_MIN_HALF_M)
        / 2.0;

    Plot::new("map_zoom")
        .height(MAP_HEIGHT)
        .data_aspect(1.0)
        .show_axes([false, false])
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .show(ui, |pu| {
            if let Some(c) = center {
                pu.set_plot_bounds(PlotBounds::from_min_max(
                    [c[0] - half, c[1] - half],
                    [c[0] + half, c[1] + half],
                ));
            }
            for s in runs {
                let pts = track_points(s, ZOOM_MAP_MAX_POINTS);
                pu.line(
                    Line::new(s.name.as_str(), PlotPoints::new(pts))
                        .color(s.color)
                        .width(2.0),
                );
                if let Some(p) = car_position(s, axis, x) {
                    pu.points(Points::new("", vec![p]).radius(6.0).color(s.color));
                }
            }
            if let Some(set) = corners {
                for c in set.list.iter() {
                    pu.text(corner_text(c));
                }
                if let Some(c) = selected.and_then(|i| set.list.get(i)) {
                    highlight_corner(pu, set, c);
                }
            }
        });
}
