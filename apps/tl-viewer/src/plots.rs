//! Channel and time-delta plots with linked x axes.

use eframe::egui::{self, Id};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, PlotUi};
use tl_analysis::Run;
use tl_analysis::series::{decimate, nearest_index, time_delta, time_delta_over_time};

use crate::labels::channel_label;
use crate::{Shown, Viewer, XAxis, x_axis};

const PLOT_HEIGHT: f32 = 150.0;
/// Zoom per scrolled point with the left button held (a wheel notch is ~50 points, ~20 %).
const WHEEL_ZOOM_PER_POINT: f32 = 0.0036;
/// Resolution of the time delta plot.
const DELTA_STEP_M: f64 = 5.0;
const DELTA_STEP_S: f64 = 0.05;

impl Viewer {
    pub(crate) fn central(&mut self, ui: &mut egui::Ui) {
        if self.opens.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label("Pick a recording on the left or use Open file...");
            });
            return;
        }
        let axis = self.settings.axis;
        // Reset every plot in the same frame, then repaint once more so the
        // linked x axes settle without waiting for mouse input.
        let reset = std::mem::take(&mut self.reset_view);
        let runs = self.shown_runs();
        let mut hover = None;
        let mut view = None;
        if reset {
            ui.ctx().request_repaint();
        }
        // Same x range for every plot when showing everything (initially, after a
        // reset or double click): otherwise each plot would fit its own data.
        let full_x = runs
            .iter()
            .filter_map(|r| {
                let xs = x_axis(r.run, axis);
                Some((*xs.first()?, *xs.last()?))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));

        let link = Id::unique("x-link");
        egui::ScrollArea::vertical()
            .id_salt("plots")
            .show(ui, |ui| {
                // Time lost (+) or gained (-) against the first shown run.
                let reference = delta_reference(&runs);
                let others: Vec<&Shown<'_>> = runs
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| Some(i) != reference)
                    .map(|(_, s)| s)
                    .collect();
                if let Some(reference) = reference.map(|i| &runs[i])
                    && !others.is_empty()
                {
                    let resp = linked_plot("delta", link, reset)
                        .y_axis_label(format!("Δt vs {} [s]", reference.name))
                        .show(ui, |pu| {
                            let mut range = None;
                            for s in others {
                                let (reference, run) = (reference.run, s.run);
                                let (r, o) = (
                                    (&reference.x_dist[..], &reference.x_time[..]),
                                    (&run.x_dist[..], &run.x_time[..]),
                                );
                                let pts = match axis {
                                    XAxis::Distance => time_delta(r, o, DELTA_STEP_M),
                                    XAxis::Time => time_delta_over_time(r, o, DELTA_STEP_S),
                                };
                                range = pts.iter().fold(range, |r, p| {
                                    let y = p[1] as f32;
                                    Some(
                                        r.map_or((y, y), |(a, b): (f32, f32)| (a.min(y), b.max(y))),
                                    )
                                });
                                pu.line(
                                    Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color),
                                );
                            }
                            finish_plot(pu, range, full_x)
                        });
                    if resp.response.hovered() {
                        hover = resp.inner;
                    }
                }
                for name in &self.channels {
                    let Some(ci) = self.catalog.iter().position(|c| &c.name == name) else {
                        continue;
                    };
                    let ch = &self.catalog[ci];
                    if runs.iter().any(|s| s.open.failed.contains(&ci)) {
                        ui.weak(format!("{name}: cannot be decoded"));
                        continue;
                    }
                    if runs.iter().any(|s| !s.open.data.contains_key(&ci)) {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("decoding {name}..."));
                        });
                        continue;
                    }
                    let label = channel_label(ch);
                    // Whole-run value range of the shown runs: zooming and
                    // panning never change the y axis.
                    let range = runs
                        .iter()
                        .filter_map(|s| s.open.ranges.get(&ci).map(|r| r[s.run.index]))
                        .filter(|(a, b)| a <= b)
                        .reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)));
                    let resp = linked_plot(("channel", ci), link, reset)
                        .y_axis_label(label)
                        .show(ui, |pu| {
                            let b = pu.plot_bounds();
                            let (lo, hi) = if pu.auto_bounds().x || b.width() <= 0.0 {
                                (f64::NEG_INFINITY, f64::INFINITY)
                            } else {
                                (b.min()[0], b.max()[0])
                            };
                            let buckets = pu.response().rect.width().max(100.0) as usize;
                            for s in &runs {
                                let Some(values) = s.open.data.get(&ci) else {
                                    continue;
                                };
                                let xs = x_axis(s.run, axis);
                                let ys = &values[s.run.frames.clone()];
                                let pts = decimate(xs, ys, lo, hi, buckets);
                                pu.line(
                                    Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color),
                                );
                            }
                            finish_plot(pu, range, full_x)
                        });
                    let b = resp.transform.bounds();
                    view = Some((b.min()[0], b.max()[0]));
                    if resp.response.hovered() {
                        hover = resp.inner.or(hover);
                    }
                }
            });
        if hover.is_some() || !ui.ctx().is_pointer_over_egui() {
            self.hover_x = hover;
        }
        if view.is_some() {
            self.view_x = view;
        }
    }
}

/// A plot of the stack: fixed height, x axis and cursor linked to the other
/// plots, zoom and drag along x only (the y axis is fixed by [`finish_plot`]).
fn linked_plot<'a>(id: impl egui::AsIdSalt, link: Id, reset: bool) -> Plot<'a> {
    let plot = Plot::new(id)
        .height(PLOT_HEIGHT)
        .link_axis(link, [true, false])
        .link_cursor(link, [true, false])
        .allow_scroll(false)
        .allow_zoom([true, false])
        .allow_drag([true, false])
        .y_axis_min_width(60.0);
    if reset { plot.reset() } else { plot }
}

/// Common end of every linked plot: fixed y range, the full x range while
/// auto-bounded, wheel zoom; returns the x coordinate under the pointer.
fn finish_plot(
    pu: &mut PlotUi<'_>,
    y_range: Option<(f32, f32)>,
    full_x: Option<(f64, f64)>,
) -> Option<f64> {
    set_y_range(pu, y_range);
    if pu.auto_bounds().x
        && let Some(full) = full_x
    {
        pu.set_plot_bounds_x(full.0..=full.1);
    }
    lmb_wheel_zoom(pu);
    pu.pointer_coordinate().map(|p| p.x)
}

/// Index (in `runs`) of the run the time delta is measured against: the
/// fastest finished run if any is shown, else the first shown run.
pub(crate) fn delta_reference(runs: &[Shown<'_>]) -> Option<usize> {
    runs.iter()
        .enumerate()
        .filter(|(_, s)| s.run.finished)
        .min_by(|a, b| a.1.run.stage_time.total_cmp(&b.1.run.stage_time))
        .map(|(i, _)| i)
        .or((!runs.is_empty()).then_some(0))
}

/// Physics frame of `run` at the cursor.
pub(crate) fn frame_at(run: &Run, axis: XAxis, x: f64) -> Option<usize> {
    nearest_index(x_axis(run, axis), x).map(|i| run.frames.start + i)
}

/// Left button held + wheel zooms the x axis around the pointer: scrolling up
/// zooms in, down zooms out. The linked plots follow. The scroll is consumed
/// so the plot list does not scroll at the same time.
fn lmb_wheel_zoom(pu: &mut PlotUi<'_>) {
    let r = pu.response();
    if !(r.contains_pointer() || r.is_pointer_button_down_on()) {
        return;
    }
    let (down, dy) = pu
        .ctx()
        .input(|i| (i.pointer.primary_down(), i.smooth_scroll_delta.y));
    if !down || dy == 0.0 {
        return;
    }
    pu.ctx()
        .input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
    let Some(PlotPoint { x, .. }) = pu.pointer_coordinate() else {
        return;
    };
    let center = PlotPoint::new(x, pu.plot_bounds().center().y);
    pu.zoom_bounds(egui::vec2((dy * WHEEL_ZOOM_PER_POINT).exp(), 1.0), center);
}

/// Min and max of `values` within each run (`(inf, -inf)` if a run has no finite value).
pub(crate) fn run_ranges(runs: &[Run], values: &[f32]) -> Vec<(f32, f32)> {
    runs.iter()
        .map(|run| {
            values[run.frames.clone()]
                .iter()
                .filter(|v| v.is_finite())
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
                    (a.min(v), b.max(v))
                })
        })
        .collect()
}

/// Fix the y axis to `range` plus a margin, so zooming the x axis never
/// rescales it.
fn set_y_range(pu: &mut PlotUi<'_>, range: Option<(f32, f32)>) {
    let Some((lo, hi)) = range else { return };
    let (lo, hi) = (f64::from(lo), f64::from(hi));
    let pad = if hi > lo { (hi - lo) * 0.05 } else { 1.0 };
    pu.set_plot_bounds_y(lo - pad..=hi + pad);
}
