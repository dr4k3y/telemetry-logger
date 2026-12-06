//! Channel and time-delta plots with linked x axes.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;

use eframe::egui::{self, Align2, Color32, Id, Stroke};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, PlotUi, Polygon, Text, VLine};
use tl_analysis::series::{decimate, nearest_index, time_delta, time_delta_over_time};
use tl_analysis::{Channel, Run, fastest_finished};

use crate::corners::{CornerMark, corner_marks, step_corner};
use crate::labels::channel_label;
use crate::{Shown, Viewer, XAxis, x_axis};

pub(crate) const PLOT_HEIGHT: f32 = 150.0;
/// Zoom per scrolled point with the left button held (a wheel notch is ~50 points, ~20 %).
const WHEEL_ZOOM_PER_POINT: f32 = 0.0036;
/// Resolution of the time delta plot.
const DELTA_STEP_M: f64 = 5.0;
const DELTA_STEP_S: f64 = 0.05;

/// Channel line key: recording path, run index, channel index, x axis.
type ChannelKey = (PathBuf, usize, usize, XAxis);
/// Time delta line key: (reference path, reference run index), (path, run index), x axis.
type DeltaKey = ((PathBuf, usize), (PathBuf, usize), XAxis);

/// Plot lines kept between frames: a line is computed again only when its
/// inputs change, so moving the pointer over the plots reuses every line.
#[derive(Default)]
pub(crate) struct LineCache {
    channels: HashMap<ChannelKey, CachedLine>,
    deltas: HashMap<DeltaKey, CachedDelta>,
}

struct CachedLine {
    /// Visible x range (bit patterns of lo and hi) and bucket count the points were made for.
    view: (u64, u64, usize),
    points: Vec<[f64; 2]>,
    /// Used in the current frame.
    used: bool,
}

struct CachedDelta {
    points: Vec<[f64; 2]>,
    /// Y range of `points`, `None` if there are none.
    range: Option<(f32, f32)>,
    /// Used in the current frame.
    used: bool,
}

impl LineCache {
    /// Points of a channel line for `view` (`lo`, `hi`, `buckets`). `compute`
    /// runs only when the line is missing or was made for another view.
    fn channel_line(
        &mut self,
        key: ChannelKey,
        (lo, hi, buckets): (f64, f64, usize),
        compute: impl FnOnce() -> Vec<[f64; 2]>,
    ) -> Vec<[f64; 2]> {
        let view = (lo.to_bits(), hi.to_bits(), buckets);
        let line = match self.channels.entry(key) {
            Entry::Occupied(entry) if entry.get().view == view => entry.into_mut(),
            Entry::Occupied(entry) => {
                let line = entry.into_mut();
                line.view = view;
                line.points = compute();
                line
            }
            Entry::Vacant(entry) => entry.insert(CachedLine {
                view,
                points: compute(),
                used: false,
            }),
        };
        line.used = true;
        line.points.clone()
    }

    /// Points of a time delta line and their y range. `compute` runs only
    /// when the line is missing.
    fn delta_line(
        &mut self,
        key: DeltaKey,
        compute: impl FnOnce() -> Vec<[f64; 2]>,
    ) -> (Vec<[f64; 2]>, Option<(f32, f32)>) {
        let line = self.deltas.entry(key).or_insert_with(|| {
            let points = compute();
            let range = points.iter().fold(None, |r, p| {
                let y = p[1] as f32;
                merge_range(r, y, y)
            });
            CachedDelta {
                points,
                range,
                used: false,
            }
        });
        line.used = true;
        (line.points.clone(), line.range)
    }

    /// Drop the lines not used since the last call.
    pub(crate) fn end_frame(&mut self) {
        self.channels.retain(|_, l| std::mem::take(&mut l.used));
        self.deltas.retain(|_, l| std::mem::take(&mut l.used));
    }

    /// Forget every line: the open recordings or their decoded values changed.
    pub(crate) fn clear(&mut self) {
        self.channels.clear();
        self.deltas.clear();
    }
}

impl Viewer {
    pub(crate) fn central(&mut self, ui: &mut egui::Ui) {
        if self.opens.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label("Pick a recording on the left or use Open file...");
            });
            return;
        }
        // Arrow keys step through the corners, unless a text field has focus
        // (the channel filter). Before the flags below are taken, so a
        // selection made in this frame applies in this frame.
        if !ui.ctx().egui_wants_keyboard_input() {
            let forward = ui.input(|i| {
                (i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowRight))
                    .then(|| i.key_pressed(egui::Key::ArrowRight))
            });
            let len = self.corners.as_ref().map_or(0, |c| c.list.len());
            if let Some(forward) = forward
                && let Some(next) = step_corner(self.selected_corner, len, forward)
            {
                self.select_corner(Some(next));
            }
        }
        // Also before the flags are taken: a page turn applies in this frame.
        self.advance_playback(ui.ctx());
        ui.horizontal(|ui| {
            self.playback_controls(ui);
            ui.separator();
            self.corner_bar(ui);
        });

        let axis = self.settings.axis;
        // Reset every plot in the same frame, then repaint once more so the
        // linked x axes settle without waiting for mouse input. A corner
        // zoom is applied the same way.
        let reset = std::mem::take(&mut self.reset_view);
        let zoom = std::mem::take(&mut self.zoom_to);
        // Lines from earlier frames. Taken out of `self` so that the plots can
        // use them while `runs` borrows it; put back after the scroll area.
        let mut lines = std::mem::take(&mut self.lines);
        let runs = self.shown_runs();
        let mut hover = None;
        let mut view = None;
        // Range of the plot under the pointer: it may have been zoomed in this
        // frame, before the other plots follow it (during playback they get
        // the old range in this frame).
        let mut active_view = None;
        if reset || zoom.is_some() {
            ui.ctx().request_repaint();
        }

        // Corner markers, once per frame, on the reference run's axis.
        let marks = match (&self.corners, delta_reference(&runs)) {
            (Some(set), Some(i)) => corner_marks(&set.list, runs[i].run, axis),
            _ => Vec::new(),
        };
        let selected = self
            .selected_corner
            .and_then(|i| self.corners.as_ref()?.list.get(i))
            .map(|c| c.number);
        let marks = Marks {
            corners: &marks,
            selected,
            play_x: self.playback.x.filter(|_| axis == XAxis::Time),
        };

        // Channels that get a plot (or a decoding line), in plot order, as
        // indices into `self.channels`; and a move asked for with the order
        // buttons, applied after the plots are drawn.
        let order: Vec<usize> = (0..self.channels.len())
            .filter(|&k| self.catalog.iter().any(|c| c.name == self.channels[k]))
            .collect();
        let mut moved = None;
        let link = Id::unique("x-link");
        egui::ScrollArea::vertical()
            .id_salt("plots")
            .show(ui, |ui| {
                // Time lost (+) or gained (-) against the first shown run.
                if let Some(reference) = delta_reference(&runs)
                    && runs.len() > 1
                    && plot_visible(ui)
                {
                    let out = delta_plot(
                        ui, &runs, reference, axis, link, reset, zoom, &marks, &mut lines,
                    );
                    hover = out.hover;
                    active_view = out.active.then_some(out.view);
                }
                for (pos, &k) in order.iter().enumerate() {
                    let name = &self.channels[k];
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
                    if !plot_visible(ui) {
                        continue;
                    }
                    let out = channel_plot(
                        ui, &runs, ci, ch, axis, link, reset, zoom, &marks, &mut lines,
                    );
                    view = Some(out.view);
                    if out.active {
                        active_view = Some(out.view);
                    }
                    hover = out.hover.or(hover);
                    if let Some(up) = order_buttons(ui, out.rect, pos, order.len()) {
                        moved = swap_for_move(&order, pos, up);
                    }
                }
            });
        lines.end_frame();
        self.lines = lines;
        if let Some((a, b)) = moved {
            self.channels.swap(a, b);
            ui.ctx().request_repaint();
        }
        let play_x = marks.play_x;
        // A click on a plot moves the playhead there (time axis only).
        if axis == XAxis::Time && hover.is_some() && ui.input(|i| i.pointer.primary_clicked()) {
            self.playback.x = hover;
        }
        // While playing the playhead is the cursor; when paused it is the
        // cursor whenever the pointer is not on a plot.
        if self.playback.playing {
            self.hover_x = play_x;
        } else if hover.is_some() || !ui.ctx().is_pointer_over_egui() {
            self.hover_x = hover.or(play_x);
        }
        if let Some(v) = active_view.or(view) {
            self.view_x = Some(v);
        }
    }
}

/// What a linked plot reports back to [`Viewer::central`].
struct PlotOut {
    /// Cursor x if the plot is hovered.
    hover: Option<f64>,
    /// Visible x range.
    view: (f64, f64),
    /// The pointer is over the plot, so it may have been zoomed or panned.
    active: bool,
    /// Frame of the plot (without the axes).
    rect: egui::Rect,
}

impl PlotOut {
    fn new(resp: &egui_plot::PlotResponse<Option<f64>>) -> Self {
        let b = resp.transform.bounds();
        Self {
            hover: resp.inner.filter(|_| resp.response.hovered()),
            view: (b.min()[0], b.max()[0]),
            active: resp.response.contains_pointer(),
            rect: resp.response.rect,
        }
    }
}

/// Time delta of every shown run against the run at index `reference`.
#[allow(clippy::too_many_arguments)]
fn delta_plot(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    reference_index: usize,
    axis: XAxis,
    link: Id,
    reset: bool,
    zoom: Option<(f64, f64)>,
    marks: &Marks<'_>,
    lines: &mut LineCache,
) -> PlotOut {
    let reference = &runs[reference_index];
    let reference_key = (reference.open.rec.path.clone(), reference.run.index);
    let full_x = full_x_range(runs, axis);
    let resp = linked_plot("delta", link, reset)
        .y_axis_label(format!("Δt vs {} [s]", reference.name))
        .show(ui, |pu| {
            let mut range = None;
            for (_, s) in runs
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != reference_index)
            {
                let (reference, run) = (reference.run, s.run);
                let key = (
                    reference_key.clone(),
                    (s.open.rec.path.clone(), run.index),
                    axis,
                );
                let (pts, line_range) = lines.delta_line(key, || {
                    let (r, o) = (
                        (&reference.x_dist[..], &reference.x_time[..]),
                        (&run.x_dist[..], &run.x_time[..]),
                    );
                    match axis {
                        XAxis::Distance => time_delta(r, o, DELTA_STEP_M),
                        XAxis::Time => time_delta_over_time(r, o, DELTA_STEP_S),
                    }
                });
                range = line_range.map_or(range, |(lo, hi)| merge_range(range, lo, hi));
                pu.line(Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color));
            }
            draw_marks(pu, marks, range);
            finish_plot(pu, range, full_x, zoom)
        });
    PlotOut::new(&resp)
}

/// Plot of channel `ci` (`ch`) for every shown run.
#[allow(clippy::too_many_arguments)]
fn channel_plot(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    ci: usize,
    ch: &Channel,
    axis: XAxis,
    link: Id,
    reset: bool,
    zoom: Option<(f64, f64)>,
    marks: &Marks<'_>,
    lines: &mut LineCache,
) -> PlotOut {
    let full_x = full_x_range(runs, axis);
    // Whole-run value range of the shown runs: zooming and
    // panning never change the y axis.
    let range = runs
        .iter()
        .filter_map(|s| s.open.ranges.get(&ci).map(|r| r[s.run.index]))
        .filter(|(a, b)| a <= b)
        .fold(None, |r, (a, b)| merge_range(r, a, b));
    let resp = linked_plot(("channel", ci), link, reset)
        .y_axis_label(channel_label(ch))
        .show(ui, |pu| {
            let b = pu.plot_bounds();
            let (lo, hi) = if pu.auto_bounds().x || b.width() <= 0.0 {
                (f64::NEG_INFINITY, f64::INFINITY)
            } else {
                (b.min()[0], b.max()[0])
            };
            let buckets = pu.response().rect.width().max(100.0) as usize;
            for s in runs {
                let Some(values) = s.open.data.get(&ci) else {
                    continue;
                };
                let key = (s.open.rec.path.clone(), s.run.index, ci, axis);
                let pts = lines.channel_line(key, (lo, hi, buckets), || {
                    let xs = x_axis(s.run, axis);
                    let ys = &values[s.run.frames.clone()];
                    decimate(xs, ys, lo, hi, buckets)
                });
                pu.line(Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color));
            }
            draw_marks(pu, marks, range);
            finish_plot(pu, range, full_x, zoom)
        });
    PlotOut::new(&resp)
}

/// x range covering every shown run. Every plot uses it while auto-bounded
/// (initially, after a reset or double click), so they do not each fit their
/// own data.
fn full_x_range(runs: &[Shown<'_>], axis: XAxis) -> Option<(f64, f64)> {
    runs.iter()
        .filter_map(|r| {
            let xs = x_axis(r.run, axis);
            Some((*xs.first()?, *xs.last()?))
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// Size of the order buttons in the corner of a channel plot.
const ORDER_BUTTON: f32 = 18.0;

/// ▲ and ▼ in the top right corner of the channel plot in `rect`, the plot
/// at `pos` of `count`. Returns `Some(true)` to move it up, `Some(false)` to
/// move it down. The buttons lie over the plot, so a click on them is not a
/// click on the plot (it does not move the playhead). They are placed
/// without moving the layout cursor (`Ui::place`, not `Ui::put`), so the
/// next plot still starts below this one.
fn order_buttons(ui: &mut egui::Ui, rect: egui::Rect, pos: usize, count: usize) -> Option<bool> {
    let size = egui::vec2(ORDER_BUTTON, ORDER_BUTTON);
    let down_at = rect.right_top() + egui::vec2(-ORDER_BUTTON - 4.0, 4.0);
    let up_at = down_at - egui::vec2(ORDER_BUTTON + 2.0, 0.0);
    let button = |enabled: bool, text: &'static str, hint: &'static str| {
        move |ui: &mut egui::Ui| {
            ui.add_enabled(enabled, egui::Button::new(text).small())
                .on_hover_text(hint)
        }
    };
    let up = ui.place(
        egui::Rect::from_min_size(up_at, size),
        button(pos > 0, "▲", "Move this plot up"),
    );
    let down = ui.place(
        egui::Rect::from_min_size(down_at, size),
        button(pos + 1 < count, "▼", "Move this plot down"),
    );
    // Tests find the buttons here (they have no fixed place on the screen).
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(order_buttons_id(pos), (up.rect, down.rect)));
    if up.clicked() {
        Some(true)
    } else if down.clicked() {
        Some(false)
    } else {
        None
    }
}

/// Where the order buttons of the plot at `pos` are kept in egui memory for
/// tests: `(up, down)` rects.
#[cfg(test)]
pub(crate) fn order_buttons_id(pos: usize) -> Id {
    Id::unique(("order_buttons", pos))
}

/// The two entries of the channel list to swap when the plot at `pos` of
/// `order` (indices into the channel list, in plot order) moves up or down.
/// `None` at either end.
fn swap_for_move(order: &[usize], pos: usize, up: bool) -> Option<(usize, usize)> {
    let other = if up { pos.checked_sub(1)? } else { pos + 1 };
    Some((*order.get(pos)?, *order.get(other)?))
}

/// Widens the y range `acc` to cover `lo..=hi`. `None` starts a new range.
fn merge_range(acc: Option<(f32, f32)>, lo: f32, hi: f32) -> Option<(f32, f32)> {
    Some(acc.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))))
}

/// Space of one plot in the stack: the full width and [`PLOT_HEIGHT`].
fn reserve_plot_space(ui: &mut egui::Ui) {
    ui.allocate_space(egui::vec2(ui.available_width(), PLOT_HEIGHT));
}

/// Reserves the space of a plot that is scrolled out of view instead of
/// drawing it. True if the plot must be drawn.
///
/// This is safe because egui_plot reads the x bounds of the link group each
/// time a plot is shown (`Plot::compute_bounds`). A plot that missed a zoom
/// or a reset picks up the current range when it scrolls back into view.
///
/// A pass that egui discards (`is_visible` is false, e.g. the first frame of
/// the scroll area) still draws every plot. A zoom or reset taken in that
/// pass is applied to the plots' stored bounds, so it is not lost.
fn plot_visible(ui: &mut egui::Ui) -> bool {
    let rect = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), PLOT_HEIGHT),
    );
    if !ui.is_visible() || ui.is_rect_visible(rect) {
        return true;
    }
    reserve_plot_space(ui);
    false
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

/// Labels are drawn only when at most this many corners are in view.
const MAX_CORNER_LABELS: usize = 40;

/// Colour of the playback line.
const PLAYHEAD: Color32 = Color32::from_rgb(0xff, 0xd0, 0x40);

/// What is drawn over the data of every plot.
pub(crate) struct Marks<'a> {
    /// Corners of the reference run on the current axis.
    pub(crate) corners: &'a [CornerMark],
    /// Number of the selected corner.
    pub(crate) selected: Option<usize>,
    /// Playback position (time axis only).
    pub(crate) play_x: Option<f64>,
}

/// Marks over the data: the playhead, then the corners (see
/// [`draw_corner_marks`]).
fn draw_marks(pu: &mut PlotUi<'_>, marks: &Marks<'_>, y_range: Option<(f32, f32)>) {
    if let Some(x) = marks.play_x {
        pu.vline(VLine::new("", x).color(PLAYHEAD).width(1.5));
    }
    draw_corner_marks(pu, marks.corners, marks.selected, y_range);
}

/// Corner markers: a dim line at every apex, `T{n}` labels near the top when
/// few corners are in view, and a band over the selected corner. The items
/// stay inside `y_range` (the fixed y axis), so they do not change it.
fn draw_corner_marks(
    pu: &mut PlotUi<'_>,
    marks: &[CornerMark],
    selected: Option<usize>,
    y_range: Option<(f32, f32)>,
) {
    let Some((lo, hi)) = y_range else { return };
    let (lo, hi) = (f64::from(lo), f64::from(hi));
    let view = pu.plot_bounds();
    let in_view = |m: &&CornerMark| (view.min()[0]..=view.max()[0]).contains(&m.x_apex);
    let visible = marks.iter().filter(in_view).count();
    for m in marks {
        pu.vline(VLine::new("", m.x_apex).color(Color32::from_gray(90)));
    }
    if visible <= MAX_CORNER_LABELS {
        for m in marks.iter().filter(in_view) {
            let at = PlotPoint::new(m.x_apex, hi);
            pu.text(Text::new("", at, format!("T{}", m.number)).anchor(Align2::CENTER_TOP));
        }
    }
    if let Some(m) = selected.and_then(|n| marks.iter().find(|m| m.number == n)) {
        let band = vec![
            [m.x_start, lo],
            [m.x_end, lo],
            [m.x_end, hi],
            [m.x_start, hi],
        ];
        let tint = Color32::from_white_alpha(25);
        pu.polygon(
            Polygon::new("", PlotPoints::new(band))
                .fill_color(tint)
                .stroke(Stroke::new(1.0, tint)),
        );
    }
}

/// Common end of every linked plot: fixed y range, the full x range while
/// auto-bounded, the zoom to a corner, wheel zoom; returns the x coordinate
/// under the pointer. Every linked plot gets the same zoom in the same frame.
fn finish_plot(
    pu: &mut PlotUi<'_>,
    y_range: Option<(f32, f32)>,
    full_x: Option<(f64, f64)>,
    zoom: Option<(f64, f64)>,
) -> Option<f64> {
    set_y_range(pu, y_range);
    if pu.auto_bounds().x
        && let Some(full) = full_x
    {
        pu.set_plot_bounds_x(full.0..=full.1);
    }
    // Applied after the auto bounds, so the corner wins.
    if let Some((lo, hi)) = zoom {
        pu.set_plot_bounds_x(lo..=hi);
    }
    lmb_wheel_zoom(pu);
    pu.pointer_coordinate().map(|p| p.x)
}

/// Index (in `runs`) of the run the time delta is measured against: the
/// fastest finished run if any is shown, else the first shown run.
pub(crate) fn delta_reference(runs: &[Shown<'_>]) -> Option<usize> {
    fastest_finished(runs.iter().enumerate(), |x| x.1.run)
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

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (f64, f64, usize) = (0.0, 10.0, 100);

    fn channel_key(run: usize) -> ChannelKey {
        (PathBuf::from("a.tlr"), run, 0, XAxis::Distance)
    }

    fn delta_key(run: usize) -> DeltaKey {
        (
            (PathBuf::from("ref.tlr"), 0),
            (PathBuf::from("a.tlr"), run),
            XAxis::Distance,
        )
    }

    fn points(y: f64) -> Vec<[f64; 2]> {
        vec![[0.0, y], [1.0, y + 1.0]]
    }

    #[test]
    fn same_key_and_view_compute_once() {
        let mut cache = LineCache::default();
        let mut runs = 0;
        for _ in 0..3 {
            let pts = cache.channel_line(channel_key(0), VIEW, || {
                runs += 1;
                points(1.0)
            });
            assert_eq!(pts, points(1.0));
        }
        assert_eq!(runs, 1);
    }

    #[test]
    fn view_change_computes_again() {
        let mut cache = LineCache::default();
        let mut runs = 0;
        cache.channel_line(channel_key(0), VIEW, || {
            runs += 1;
            points(1.0)
        });
        // A new x range, then a new bucket count, each gives a new line.
        let pts = cache.channel_line(channel_key(0), (0.0, 20.0, 100), || {
            runs += 1;
            points(2.0)
        });
        assert_eq!(pts, points(2.0));
        cache.channel_line(channel_key(0), (0.0, 20.0, 50), || {
            runs += 1;
            points(3.0)
        });
        assert_eq!(runs, 3);
    }

    #[test]
    fn clear_computes_again() {
        let mut cache = LineCache::default();
        let mut runs = 0;
        cache.channel_line(channel_key(0), VIEW, || {
            runs += 1;
            points(1.0)
        });
        cache.delta_line(delta_key(1), || {
            runs += 1;
            points(1.0)
        });
        cache.clear();
        cache.channel_line(channel_key(0), VIEW, || {
            runs += 1;
            points(1.0)
        });
        cache.delta_line(delta_key(1), || {
            runs += 1;
            points(1.0)
        });
        assert_eq!(runs, 4);
    }

    #[test]
    fn end_frame_drops_unused_lines() {
        let mut cache = LineCache::default();
        cache.channel_line(channel_key(0), VIEW, || points(1.0));
        cache.channel_line(channel_key(1), VIEW, || points(1.0));
        cache.delta_line(delta_key(0), || points(1.0));
        cache.delta_line(delta_key(1), || points(1.0));
        cache.end_frame();

        // Next frame: only run 0 and its delta are used.
        cache.channel_line(channel_key(0), VIEW, || points(1.0));
        cache.delta_line(delta_key(0), || points(1.0));
        cache.end_frame();
        assert_eq!(cache.channels.len(), 1);
        assert_eq!(cache.deltas.len(), 1);

        // The kept lines are not computed again; the dropped ones are.
        let mut runs = 0;
        cache.channel_line(channel_key(0), VIEW, || {
            runs += 1;
            points(1.0)
        });
        cache.channel_line(channel_key(1), VIEW, || {
            runs += 1;
            points(1.0)
        });
        cache.delta_line(delta_key(0), || {
            runs += 1;
            points(1.0)
        });
        cache.delta_line(delta_key(1), || {
            runs += 1;
            points(1.0)
        });
        assert_eq!(runs, 2);
    }

    #[test]
    fn delta_range_is_the_y_range_of_its_points() {
        let mut cache = LineCache::default();
        let pts = vec![[0.0, 1.0], [1.0, -2.0], [2.0, 3.0]];
        let (_, range) = cache.delta_line(delta_key(0), || pts.clone());
        assert_eq!(range, Some((-2.0, 3.0)));
        let (_, range) = cache.delta_line(delta_key(1), Vec::new);
        assert_eq!(range, None);
    }

    /// Runs `f` once in a headless 800×600 frame.
    fn run_headless(mut f: impl FnMut(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| f(ui));
        // No GPU here: texture changes are dropped, as in `bench::frame`.
        out.textures_delta.clear();
    }

    #[test]
    fn reserved_space_matches_a_drawn_plot() {
        let (mut drawn, mut reserved) = (0.0, 0.0);
        run_headless(|ui| {
            let top = ui.cursor().min.y;
            linked_plot("a", Id::unique("x-link"), false).show(ui, |_| ());
            drawn = ui.cursor().min.y - top;

            let top = ui.cursor().min.y;
            reserve_plot_space(ui);
            reserved = ui.cursor().min.y - top;
        });
        assert!(drawn > 0.0, "the plot moved the cursor by {drawn}");
        assert!(
            (drawn - reserved).abs() <= 0.5,
            "drawn {drawn} px, reserved {reserved} px"
        );
    }

    #[test]
    fn plot_below_the_clip_rect_is_skipped() {
        let mut visible = None;
        run_headless(|ui| {
            // Clip rect: the top 50 px. The cursor ends up near y = 200.
            ui.set_clip_rect(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 50.0),
            ));
            ui.allocate_space(egui::vec2(800.0, 200.0));
            visible = Some(plot_visible(ui));
        });
        assert_eq!(visible, Some(false));
    }

    #[test]
    fn plot_inside_the_clip_rect_is_drawn() {
        let mut visible = None;
        run_headless(|ui| {
            ui.set_clip_rect(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            ));
            ui.allocate_space(egui::vec2(800.0, 200.0));
            visible = Some(plot_visible(ui));
        });
        assert_eq!(visible, Some(true));
    }

    #[test]
    fn plot_is_drawn_in_an_invisible_pass() {
        // Like a pass egui discards: outside the clip rect, but still drawn.
        let mut visible = None;
        run_headless(|ui| {
            ui.set_clip_rect(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 50.0),
            ));
            ui.allocate_space(egui::vec2(800.0, 200.0));
            ui.set_invisible();
            visible = Some(plot_visible(ui));
        });
        assert_eq!(visible, Some(true));
    }

    #[test]
    fn plots_swap_with_their_plotted_neighbour() {
        // Channel 1 has no plot (not in the recording): moving skips it.
        let order = [0, 2, 3];
        assert_eq!(swap_for_move(&order, 1, true), Some((2, 0)));
        assert_eq!(swap_for_move(&order, 1, false), Some((2, 3)));
        assert_eq!(swap_for_move(&order, 0, true), None);
        assert_eq!(swap_for_move(&order, 2, false), None);
        assert_eq!(swap_for_move(&[], 0, false), None);
    }
}
