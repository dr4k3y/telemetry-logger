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
        // Before the flags below are taken, so a selection made in this frame
        // applies in this frame.
        self.corner_keys(ui);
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
        let mut out = FrameOut::default();
        if reset || zoom.is_some() {
            ui.ctx().request_repaint();
        }

        // Corner markers, once per frame, on the reference run's axis.
        let (corner_list, selected) = self.corner_marks_for(&runs, axis);
        let marks = Marks {
            corners: &corner_list,
            selected,
            play_x: self.playback.x.filter(|_| axis == XAxis::Time),
        };

        // Channels that get a plot (or a decoding line), in plot order, as
        // indices into `self.channels`. `slots` gets the top and bottom (y)
        // of each of them, to find where a dragged plot is dropped.
        let order = self.plot_order();
        let mut slots: Vec<(f32, f32)> = Vec::with_capacity(order.len());
        let dragged = self.plot_drag.as_deref();
        let frame = PlotFrame {
            runs: &runs,
            axis,
            link: Id::unique("x-link"),
            reset,
            zoom,
            marks: &marks,
            dragged,
        };
        egui::ScrollArea::vertical()
            .id_salt("plots")
            .show(ui, |ui| {
                // Time lost (+) or gained (-) against the first shown run.
                if let Some(reference) = delta_reference(&runs)
                    && runs.len() > 1
                    && plot_visible(ui)
                {
                    let o = frame.delta_plot(ui, reference, &mut lines);
                    out.hover = o.hover;
                    out.active_view = o.active.then_some(o.view);
                }
                for &k in &order {
                    let top = ui.cursor().min.y;
                    frame.channel_entry(ui, &self.catalog, &self.channels[k], &mut lines, &mut out);
                    slots.push((top, ui.cursor().min.y));
                }
                if let Some(name) = dragged {
                    drag_feedback(ui, &order, &self.channels, &slots, name);
                }
            });
        lines.end_frame();
        self.lines = lines;
        if out.drag_started.is_some() {
            self.plot_drag = out.drag_started.take();
        }
        self.drop_plot(ui.ctx(), &order, &slots);
        self.follow_plots(ui, axis, marks.play_x, &out);
    }

    /// The corner marks of the reference run on `axis`, and the number of the
    /// selected corner.
    fn corner_marks_for(
        &self,
        runs: &[Shown<'_>],
        axis: XAxis,
    ) -> (Vec<CornerMark>, Option<usize>) {
        let list = match (&self.corners, delta_reference(runs)) {
            (Some(set), Some(i)) => corner_marks(&set.list, runs[i].run, axis),
            _ => Vec::new(),
        };
        let selected = self
            .selected_corner
            .and_then(|i| self.corners.as_ref()?.list.get(i))
            .map(|c| c.number);
        (list, selected)
    }

    /// Channels that get a plot (or a decoding line), in plot order, as
    /// indices into `self.channels`.
    fn plot_order(&self) -> Vec<usize> {
        (0..self.channels.len())
            .filter(|&k| self.catalog.iter().any(|c| c.name == self.channels[k]))
            .collect()
    }

    /// Arrow keys step through the corners, unless a text field has focus
    /// (the channel filter).
    fn corner_keys(&mut self, ui: &egui::Ui) {
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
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

    /// After the plots: a click moves the playhead, and the cursor and the
    /// visible range follow what the plots reported.
    fn follow_plots(&mut self, ui: &egui::Ui, axis: XAxis, play_x: Option<f64>, out: &FrameOut) {
        let hover = out.hover;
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
        if let Some(v) = out.active_view.or(out.view) {
            self.view_x = Some(v);
        }
    }
}

/// What the plots of one frame report back to [`Viewer::central`].
#[derive(Default)]
struct FrameOut {
    /// Cursor x of the hovered plot.
    hover: Option<f64>,
    /// Visible x range of the last plot.
    view: Option<(f64, f64)>,
    /// Range of the plot under the pointer: it may have been zoomed in this
    /// frame, before the other plots follow it (during playback they get
    /// the old range in this frame).
    active_view: Option<(f64, f64)>,
    /// A plot handle was grabbed: the channel name.
    drag_started: Option<String>,
}

/// What every plot of one frame shares.
struct PlotFrame<'a> {
    runs: &'a [Shown<'a>],
    axis: XAxis,
    link: Id,
    reset: bool,
    zoom: Option<(f64, f64)>,
    marks: &'a Marks<'a>,
    /// The channel whose plot is being dragged.
    dragged: Option<&'a str>,
}

impl PlotFrame<'_> {
    /// The plot of channel `name` with its drag handle, or a line saying why
    /// there is none.
    fn channel_entry(
        &self,
        ui: &mut egui::Ui,
        catalog: &[Channel],
        name: &String,
        lines: &mut LineCache,
        out: &mut FrameOut,
    ) {
        let runs = self.runs;
        let Some(ci) = catalog.iter().position(|c| &c.name == name) else {
            return;
        };
        if runs.iter().any(|s| s.open.failed.contains(&ci)) {
            ui.weak(format!("{name}: cannot be decoded"));
            return;
        }
        if runs.iter().any(|s| !s.open.data.contains_key(&ci)) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("decoding {name}..."));
            });
            return;
        }
        if !plot_visible(ui) {
            return;
        }
        let left = ui.cursor().min.x;
        let o = self.channel_plot(ui, ci, &catalog[ci], lines);
        out.view = Some(o.view);
        if o.active {
            out.active_view = Some(o.view);
        }
        out.hover = o.hover.or(out.hover);
        let handle = handle_rect(left, o.rect);
        let dragging = self.dragged == Some(name.as_str());
        if plot_handle(ui, handle, name, dragging).drag_started() {
            out.drag_started = Some(name.clone());
        }
    }
}

impl Viewer {
    /// While a plot is dragged by its handle: when the left button is let
    /// go, move it to where it was dropped. Works the same while playing:
    /// only the order of the ticked channels changes.
    fn drop_plot(&mut self, ctx: &egui::Context, order: &[usize], slots: &[(f32, f32)]) {
        let Some(name) = self.plot_drag.clone() else {
            return;
        };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        ctx.request_repaint();
        let (down, y) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        if down {
            return;
        }
        self.plot_drag = None;
        let from = order.iter().position(|&k| self.channels[k] == name);
        if let (Some(from), Some(p)) = (from, y) {
            let to = drop_index(slots, from, p.y);
            move_plot(&mut self.channels, order, from, to);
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

impl PlotFrame<'_> {
    /// Time delta of every shown run against the run at index `reference`.
    fn delta_plot(
        &self,
        ui: &mut egui::Ui,
        reference_index: usize,
        lines: &mut LineCache,
    ) -> PlotOut {
        let Self {
            runs,
            axis,
            link,
            reset,
            zoom,
            marks,
            ..
        } = *self;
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
    fn channel_plot(
        &self,
        ui: &mut egui::Ui,
        ci: usize,
        ch: &Channel,
        lines: &mut LineCache,
    ) -> PlotOut {
        let Self {
            runs,
            axis,
            link,
            reset,
            zoom,
            marks,
            ..
        } = *self;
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

/// Width of the y axis title at the left edge of a plot; the drag handle
/// starts right of it.
const TITLE_WIDTH: f32 = 20.0;
/// Grip of the drag handle: distance of its first column of dots from the
/// left of the strip, distance between dots, number of rows.
const GRIP_X: f32 = 4.0;
const GRIP_STEP: f32 = 4.5;
const GRIP_ROWS: usize = 4;
/// Pointer this close (points) to the top or bottom of the plot list
/// scrolls it while a plot is dragged.
const DRAG_SCROLL_EDGE: f32 = 40.0;
/// Fastest scroll while dragging (points per frame).
const DRAG_SCROLL_SPEED: f32 = 12.0;
/// Colour of the line that shows where a dragged plot lands.
const DROP_LINE: Color32 = Color32::from_rgb(0x4e, 0xa1, 0xff);

/// The drag handle of a plot whose frame is `frame` and whose widget starts
/// at x `left`: the y axis strip between the axis title and the frame.
fn handle_rect(left: f32, frame: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(left + TITLE_WIDTH, frame.top()),
        egui::pos2(frame.left() - 2.0, frame.bottom()),
    )
}

/// The handle of the plot of channel `name`: a strip with a grip (shaded
/// while hovered or dragged),
/// dragged with the left button to move the plot. It lies over the y axis,
/// which does not zoom (see [`linked_plot`]).
fn plot_handle(ui: &mut egui::Ui, rect: egui::Rect, name: &str, dragging: bool) -> egui::Response {
    let resp = ui
        .interact(rect, Id::unique(("plot_handle", name)), egui::Sense::drag())
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag to move this plot");
    // Tests find the handle here (it has no fixed place on the screen).
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(handle_id(name), rect));
    let active = dragging || resp.hovered();
    let painter = ui.painter();
    // The strip is shaded only while it is used, so it does not cover the
    // axis numbers.
    if active {
        let alpha = if dragging { 30 } else { 18 };
        painter.rect_filled(rect, 3.0, Color32::from_white_alpha(alpha));
    }
    // Grip: two columns of dots next to the title, centred in height. The
    // axis numbers are right-aligned at the frame, so they stay clear of it.
    let grip = Color32::from_gray(if active { 210 } else { 120 });
    let rows = (GRIP_ROWS as f32 - 1.0) / 2.0;
    for col in [GRIP_X, GRIP_X + GRIP_STEP] {
        for row in 0..GRIP_ROWS {
            let dy = (row as f32 - rows) * GRIP_STEP;
            let at = egui::pos2(rect.left() + col, rect.center().y + dy);
            painter.circle_filled(at, 1.3, grip);
        }
    }
    resp
}

/// Where the handle of channel `name` is kept in egui memory for tests.
#[cfg(test)]
pub(crate) fn handle_id(name: &str) -> Id {
    Id::unique(("plot_handle_rect", name))
}

/// While the plot of channel `name` is dragged: a line where it would land,
/// its name at the pointer, and scrolling at the top and bottom edges.
fn drag_feedback(
    ui: &mut egui::Ui,
    order: &[usize],
    channels: &[String],
    slots: &[(f32, f32)],
    name: &str,
) {
    let Some(p) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let clip = ui.clip_rect();
    let scroll = edge_scroll(p.y, clip.top(), clip.bottom());
    if scroll != 0.0 {
        ui.scroll_with_delta(egui::vec2(0.0, scroll));
    }
    if let Some(from) = order.iter().position(|&k| channels[k] == name)
        && let Some(y) = drop_line_y(slots, from, drop_index(slots, from, p.y))
    {
        let x = ui.max_rect().x_range();
        ui.painter().hline(x, y, Stroke::new(3.0, DROP_LINE));
    }
    let layer = egui::LayerId::new(egui::Order::Tooltip, Id::unique("plot_drag"));
    ui.ctx().layer_painter(layer).text(
        p + egui::vec2(14.0, 0.0),
        Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(14.0),
        ui.visuals().strong_text_color(),
    );
}

/// Scroll (points) for a pointer at `y` in a list shown between `top` and
/// `bottom`: positive near the top (shows what is above), negative near the
/// bottom, faster closer to the edge, 0 elsewhere.
fn edge_scroll(y: f32, top: f32, bottom: f32) -> f32 {
    let near = |d: f32| ((DRAG_SCROLL_EDGE - d) / DRAG_SCROLL_EDGE).clamp(0.0, 1.0);
    if y < top + DRAG_SCROLL_EDGE {
        DRAG_SCROLL_SPEED * near(y - top)
    } else if y > bottom - DRAG_SCROLL_EDGE {
        -DRAG_SCROLL_SPEED * near(bottom - y)
    } else {
        0.0
    }
}

/// Place (in the order without it) where the entry `from` of `slots` (top
/// and bottom y of each entry) lands when dropped at `y`: before every other
/// entry whose middle is below `y`.
fn drop_index(slots: &[(f32, f32)], from: usize, y: f32) -> usize {
    slots
        .iter()
        .enumerate()
        .filter(|&(i, &(top, bottom))| i != from && (top + bottom) / 2.0 < y)
        .count()
}

/// y of the line that shows where entry `from` lands at place `to` (see
/// [`drop_index`]); `None` if it stays where it is.
fn drop_line_y(slots: &[(f32, f32)], from: usize, to: usize) -> Option<f32> {
    if to == from {
        return None;
    }
    let others: Vec<&(f32, f32)> = slots
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != from)
        .map(|(_, s)| s)
        .collect();
    match to.checked_sub(1) {
        None => others.first().map(|s| s.0),
        Some(before) => others.get(before).map(|s| s.1),
    }
}

/// Move the plot at place `from` of `order` (indices into `channels`, in
/// plot order) to place `to` of the order without it. Channels outside
/// `order` keep their places.
fn move_plot(channels: &mut [String], order: &[usize], from: usize, to: usize) {
    let mut names: Vec<String> = order.iter().map(|&k| channels[k].clone()).collect();
    if from >= names.len() {
        return;
    }
    let name = names.remove(from);
    names.insert(to.min(names.len()), name);
    for (&k, name) in order.iter().zip(names) {
        channels[k] = name;
    }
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
        // The y axis strip is the drag handle that moves the plot.
        .allow_axis_zoom_drag([true, false])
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
    fn plots_are_dropped_between_the_others() {
        // Three entries 100 points high.
        let slots = [(0.0, 100.0), (100.0, 200.0), (200.0, 300.0)];
        // The first one dropped low in the second: after it.
        assert_eq!(drop_index(&slots, 0, 160.0), 1);
        // Dropped above the middle of the second: stays first.
        assert_eq!(drop_index(&slots, 0, 140.0), 0);
        assert_eq!(drop_line_y(&slots, 0, 0), None);
        // The last one dropped at the top: first, the line above the first.
        assert_eq!(drop_index(&slots, 2, 10.0), 0);
        assert_eq!(drop_line_y(&slots, 2, 0), Some(0.0));
        // Below everything: last, the line under the last other entry.
        assert_eq!(drop_index(&slots, 0, 999.0), 2);
        assert_eq!(drop_line_y(&slots, 0, 2), Some(300.0));
    }

    #[test]
    fn moving_a_plot_keeps_other_channels_in_place() {
        let mut channels: Vec<String> = ["a", "x", "b", "c"].map(String::from).to_vec();
        // "x" has no plot.
        let order = [0, 2, 3];
        move_plot(&mut channels, &order, 0, 2);
        assert_eq!(channels, ["b", "x", "c", "a"]);
        move_plot(&mut channels, &order, 2, 0);
        assert_eq!(channels, ["a", "x", "b", "c"]);
        move_plot(&mut channels, &order, 9, 0);
        assert_eq!(channels, ["a", "x", "b", "c"]);
    }

    #[test]
    fn dragging_scrolls_only_near_the_edges() {
        assert_eq!(edge_scroll(500.0, 0.0, 1000.0), 0.0);
        assert!(edge_scroll(5.0, 0.0, 1000.0) > 0.0);
        assert!(edge_scroll(995.0, 0.0, 1000.0) < 0.0);
        assert!(edge_scroll(1.0, 0.0, 1000.0) > edge_scroll(30.0, 0.0, 1000.0));
    }
}
