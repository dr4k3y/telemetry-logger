//! Track maps: the whole stage and a close-up that follows the plots.

use std::ops::Range;

use eframe::egui::{self, Color32};
use egui_plot::{Line, Plot, PlotBounds, PlotPoint, PlotPoints, PlotUi, Points, Text};
use tl_analysis::series::nearest_index;
use tl_analysis::{Corner, Run};

use crate::corners::CornerSet;
use crate::plots::delta_reference;
use crate::{Shown, XAxis, x_axis};

const MAP_HEIGHT: f32 = 340.0;
pub(crate) const MAP_MAX_POINTS: usize = 4000;
/// The close-up map draws the whole run in more detail (~1 m between points on a 12 km stage).
pub(crate) const ZOOM_MAP_MAX_POINTS: usize = 20_000;
/// Smallest area around the car shown by the close-up map.
const ZOOM_MAP_MIN_HALF_M: f64 = 25.0;
/// Margin the stage map's automatic bounds add on each side, as a fraction
/// of the track size (`egui_plot`'s default).
const FIT_MARGIN: f64 = 0.05;

/// Plot position of a map position `[east, north]` (north up).
pub(crate) fn map_point(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

/// Map positions thinned to at most ~`max_points`: every `step`-th sample,
/// starting with the first one.
pub(crate) fn thin(positions: &[[f32; 2]], max_points: usize) -> Vec<PlotPoint> {
    let step = positions.len().div_ceil(max_points.max(1)).max(1);
    positions
        .iter()
        .step_by(step)
        .map(|&p| {
            let [x, y] = map_point(p);
            PlotPoint::new(x, y)
        })
        .collect()
}

/// The thinned tracks of one run, made once when the recording is opened.
pub(crate) struct Tracks {
    /// Thinned to [`MAP_MAX_POINTS`], for the stage map.
    pub(crate) whole: Vec<PlotPoint>,
    /// Thinned to [`ZOOM_MAP_MAX_POINTS`], for the close-up map.
    pub(crate) close: Vec<PlotPoint>,
}

/// Tracks of the run whose position samples are `pos` in `positions`. A bad
/// range gives empty tracks.
pub(crate) fn run_tracks(positions: &[[f32; 2]], pos: Range<usize>) -> Tracks {
    let samples = positions.get(pos).unwrap_or_default();
    Tracks {
        whole: thin(samples, MAP_MAX_POINTS),
        close: thin(samples, ZOOM_MAP_MAX_POINTS),
    }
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
                if let Some(t) = s.open.tracks.get(s.run.index) {
                    pu.line(
                        Line::new(s.name.as_str(), PlotPoints::Borrowed(&t.whole)).color(s.color),
                    );
                }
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

/// Indices of the samples of a path with sorted distances `dist` that lie in
/// `start..=end`. Same as filtering with `(start..=end).contains(d)`, but
/// found by binary search. An empty range if `start > end`.
pub(crate) fn corner_span(dist: &[f64], start: f64, end: f64) -> Range<usize> {
    let from = dist.partition_point(|&d| d < start);
    let to = dist.partition_point(|&d| d <= end);
    from..to.max(from)
}

/// The stretch of the reference path that belongs to corner `c`, in white.
fn highlight_corner(pu: &mut PlotUi<'_>, set: &CornerSet, c: &Corner) {
    let (dist, pos) = &*set.path;
    let n = dist.len().min(pos.len());
    let span = corner_span(&dist[..n], c.start, c.end);
    let pts: Vec<[f64; 2]> = pos[span].iter().map(|&p| map_point(p)).collect();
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

/// True if `p` lies in the box of half-widths `half` (east, north) around
/// `center` (edges included).
pub(crate) fn in_box(p: [f64; 2], center: [f64; 2], half: [f64; 2]) -> bool {
    (p[0] - center[0]).abs() <= half[0] && (p[1] - center[1]).abs() <= half[1]
}

/// Labels a little outside the visible area are still drawn, so a label
/// whose text reaches into view is not cut off.
const LABEL_MARGIN: f64 = 1.2;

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

/// The area the stage map fits to: the box around the tracks of `runs`,
/// with [`FIT_MARGIN`] on each side, as `(min, max)`. `None` without tracks.
pub(crate) fn fit_box(runs: &[Shown<'_>]) -> Option<([f64; 2], [f64; 2])> {
    let points = runs
        .iter()
        .filter_map(|s| s.open.tracks.get(s.run.index))
        .flat_map(|t| &t.whole);
    let mut found = None::<([f64; 2], [f64; 2])>;
    for p in points {
        let (min, max) = found.get_or_insert(([p.x, p.y], [p.x, p.y]));
        *min = [min[0].min(p.x), min[1].min(p.y)];
        *max = [max[0].max(p.x), max[1].max(p.y)];
    }
    found.map(|(min, max)| {
        let pad = [
            (max[0] - min[0]) * FIT_MARGIN,
            (max[1] - min[1]) * FIT_MARGIN,
        ];
        (
            [min[0] - pad[0], min[1] - pad[1]],
            [max[0] + pad[0], max[1] + pad[1]],
        )
    })
}

/// Bounds `(min, max)` of the close-up map on a plot of `size` (points):
/// `half` metres around `car` on the shorter side (more on the longer
/// side, for the 1:1 aspect). Zoomed out as far as the stage map (`fit`),
/// it shows exactly what the stage map shows: the view never grows past
/// `fit`, and the centre moves from the car towards the middle of `fit` so
/// the view stays inside it. Zoomed in, the car stays in the centre.
pub(crate) fn close_up_bounds(
    car: [f64; 2],
    half: f64,
    fit: Option<([f64; 2], [f64; 2])>,
    size: egui::Vec2,
) -> ([f64; 2], [f64; 2]) {
    let (w, h) = (f64::from(size.x.max(1.0)), f64::from(size.y.max(1.0)));
    // Visible half-width per axis for a `half` of 1.
    let aspect = [(w / h).max(1.0), (h / w).max(1.0)];
    let Some((fmin, fmax)) = fit else {
        let v = [half * aspect[0], half * aspect[1]];
        return (
            [car[0] - v[0], car[1] - v[1]],
            [car[0] + v[0], car[1] + v[1]],
        );
    };
    let fit_half = [(fmax[0] - fmin[0]) / 2.0, (fmax[1] - fmin[1]) / 2.0];
    let fit_mid = [(fmin[0] + fmax[0]) / 2.0, (fmin[1] + fmax[1]) / 2.0];
    // The stage map expands its box to the plot's aspect: the same view.
    let fit_scale = (fit_half[0] / aspect[0]).max(fit_half[1] / aspect[1]);
    let half = half.min(fit_scale);
    let mut min = [0.0; 2];
    let mut max = [0.0; 2];
    for a in 0..2 {
        let v = half * aspect[a];
        let room = fit_half[a] - v;
        let c = if room <= 0.0 {
            fit_mid[a]
        } else {
            car[a].clamp(fit_mid[a] - room, fit_mid[a] + room)
        };
        min[a] = c - v;
        max[a] = c + v;
    }
    (min, max)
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
/// show (the visible distance), centred on the car of the run the time
/// delta is measured against (see [`delta_reference`]) at the cursor (or at
/// the middle of the visible range). Zoomed out to the whole run it shows
/// the same area at the same scale as the stage map (see
/// [`close_up_bounds`]). Every corner gets a label; the selected corner is
/// highlighted.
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
    let fit = fit_box(runs);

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
            let size = pu.response().rect.size();
            // The view: its centre and its half-widths (east, north).
            let mut view = None;
            if let Some(c) = center {
                let (min, max) = close_up_bounds(c, half, fit, size);
                pu.set_plot_bounds(PlotBounds::from_min_max(min, max));
                view = Some((
                    [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
                    [
                        (max[0] - min[0]) / 2.0 * LABEL_MARGIN,
                        (max[1] - min[1]) / 2.0 * LABEL_MARGIN,
                    ],
                ));
            }
            for s in runs {
                if let Some(t) = s.open.tracks.get(s.run.index) {
                    pu.line(
                        Line::new(s.name.as_str(), PlotPoints::Borrowed(&t.close))
                            .color(s.color)
                            .width(2.0),
                    );
                }
                if let Some(p) = car_position(s, axis, x) {
                    pu.points(Points::new("", vec![p]).radius(6.0).color(s.color));
                }
            }
            if let Some(set) = corners {
                for c in set.list.iter() {
                    // Labels far outside the visible area are not drawn.
                    // Without a centre every label is drawn, as before.
                    if view.is_none_or(|(ce, halves)| in_box(c.apex_pos, ce, halves)) {
                        pu.text(corner_text(c));
                    }
                }
                if let Some(c) = selected.and_then(|i| set.list.get(i)) {
                    highlight_corner(pu, set, c);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> Vec<[f32; 2]> {
        (0..n).map(|i| [i as f32, 2.0 * i as f32]).collect()
    }

    #[test]
    fn thin_keeps_first_point_and_limit() {
        let positions = line(1000);
        for max in [1, 7, 30, 999] {
            let thinned = thin(&positions, max);
            assert!(thinned.len() <= max, "max {max}: {}", thinned.len());
            assert_eq!((thinned[0].x, thinned[0].y), (0.0, 0.0), "max {max}");
        }
    }

    #[test]
    fn thin_leaves_short_input_unchanged() {
        let positions = line(10);
        for max in [10, 11, 100] {
            let thinned = thin(&positions, max);
            assert_eq!(thinned.len(), 10, "max {max}");
            for (p, t) in positions.iter().zip(&thinned) {
                assert_eq!([t.x, t.y], map_point(*p));
            }
        }
        assert!(thin(&[], 5).is_empty());
    }

    #[test]
    fn corner_span_matches_filter() {
        // Sorted, with repeated distances and values on the ends.
        let dist = [0.0, 1.0, 1.0, 2.0, 3.5, 3.5, 3.5, 5.0, 7.0, 7.0, 9.0];
        let cases = [
            (1.0, 3.5),
            (0.5, 1.0),
            (3.5, 3.5),
            (3.6, 4.0),
            (-1.0, 0.0),
            (9.0, 20.0),
            (5.0, 4.0),
            (0.0, 9.0),
            (10.0, 11.0),
            (1.0, 1.0),
            (2.5, 2.5),
            (7.0, 7.0),
        ];
        for (start, end) in cases {
            let oracle: Vec<usize> = (0..dist.len())
                .filter(|&i| (start..=end).contains(&dist[i]))
                .collect();
            let span = corner_span(&dist, start, end);
            let got: Vec<usize> = span.collect();
            assert_eq!(got, oracle, "span {start}..={end}");
        }
    }

    #[test]
    fn in_box_includes_edges_on_both_axes() {
        let center = [10.0, 20.0];
        let half = [5.0, 2.0];
        assert!(in_box([10.0, 20.0], center, half));
        assert!(in_box([15.0, 22.0], center, half));
        assert!(in_box([5.0, 18.0], center, half));
        assert!(!in_box([15.1, 20.0], center, half));
        assert!(!in_box([10.0, 22.5], center, half));
        assert!(!in_box([4.9, 20.0], center, half));
    }

    #[test]
    fn close_up_covers_the_longer_side() {
        // A map twice as wide as high shows twice the distance east-west.
        let (min, max) = close_up_bounds([0.0, 0.0], 100.0, None, egui::vec2(400.0, 200.0));
        assert_eq!((min, max), ([-200.0, -100.0], [200.0, 100.0]));
        let (min, max) = close_up_bounds([0.0, 0.0], 100.0, None, egui::vec2(200.0, 400.0));
        assert_eq!((min, max), ([-100.0, -200.0], [100.0, 200.0]));
    }

    /// A stage 2000 m east-west and 500 m north-south, on a square map.
    const FIT: ([f64; 2], [f64; 2]) = ([0.0, 0.0], [2000.0, 500.0]);
    const SQUARE: egui::Vec2 = egui::vec2(300.0, 300.0);

    #[test]
    fn zoomed_in_the_car_stays_in_the_centre() {
        let (min, max) = close_up_bounds([700.0, 250.0], 50.0, Some(FIT), SQUARE);
        assert_eq!((min, max), ([650.0, 200.0], [750.0, 300.0]));
    }

    #[test]
    fn zoomed_out_it_shows_what_the_stage_map_shows() {
        // The stage map fits 2000 m into the square and centres the stage.
        let stage = ([0.0, -750.0], [2000.0, 1250.0]);
        for car in [[0.0, 0.0], [700.0, 250.0], [2000.0, 500.0]] {
            for half in [1000.0, 5000.0] {
                assert_eq!(close_up_bounds(car, half, Some(FIT), SQUARE), stage);
            }
        }
    }

    #[test]
    fn between_the_view_stays_inside_the_stage_box() {
        // 800 m wide around a car near the west end: moved east to fit.
        let (min, max) = close_up_bounds([100.0, 250.0], 400.0, Some(FIT), SQUARE);
        assert_eq!(min[0], 0.0);
        assert_eq!(max[0], 800.0);
        // North-south the view is larger than the stage: centred on it.
        assert_eq!((min[1] + max[1]) / 2.0, 250.0);
    }

    #[test]
    fn car_positions_are_interpolated() {
        let xs = [0.0, 1.0, 2.0];
        let ys = [10.0, 20.0, 40.0];
        assert_eq!(lerp_at(&xs, &ys, 0.5), Some(15.0));
        assert_eq!(lerp_at(&xs, &ys, 1.5), Some(30.0));
        // Clamped to the ends; no samples give nothing.
        assert_eq!(lerp_at(&xs, &ys, -1.0), Some(10.0));
        assert_eq!(lerp_at(&xs, &ys, 9.0), Some(40.0));
        assert_eq!(lerp_at(&[], &[], 1.0), None);

        let pos_t = [0.0, 0.1, 5.0];
        let positions = [[0.0, 0.0], [10.0, 20.0], [100.0, 100.0]];
        assert_eq!(lerp_position(&pos_t, &positions, 0.05), Some([5.0, 10.0]));
        // Across a long gap the nearest sample is used, not a line through it.
        assert_eq!(lerp_position(&pos_t, &positions, 1.0), Some([10.0, 20.0]));
        assert_eq!(lerp_position(&pos_t, &positions, 4.9), Some([100.0, 100.0]));
        assert_eq!(lerp_position(&[], &[], 1.0), None);
    }
}
