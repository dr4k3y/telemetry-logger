//! Real-time playback: a playhead moves along the time axis at the speed the
//! runs were driven (or faster/slower). The cursor values and the cars on the
//! maps follow it. It works at any zoom: the view keeps its width and turns
//! a page when the playhead nears its right edge.

use eframe::egui;
use tl_analysis::Run;
use tl_analysis::series::time_at_distance;

use crate::plots::delta_reference;
use crate::{Viewer, XAxis, x_axis};

/// Playback speeds offered in the selector.
const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
/// The view turns a page when the playhead passes this fraction of its width.
const PAGE_AT: f64 = 0.9;
/// After a page turn the playhead sits at this fraction of the width.
const PAGE_TO: f64 = 0.1;
/// Longest frame step (s): a stalled frame does not make the playhead jump.
const MAX_STEP_S: f64 = 0.1;

/// Playback state.
pub(crate) struct Playback {
    pub(crate) playing: bool,
    /// Playhead on the time axis (s); kept while paused.
    pub(crate) x: Option<f64>,
    pub(crate) speed: f64,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            playing: false,
            x: None,
            speed: 1.0,
        }
    }
}

impl Viewer {
    /// Play/Pause button, speed and playhead time, shown above the plots.
    pub(crate) fn playback_controls(&mut self, ui: &mut egui::Ui) {
        let label = if self.playback.playing {
            "Pause"
        } else {
            "Play"
        };
        if ui
            .button(label)
            .on_hover_text(
                "Play the runs in real time (Space). Switches the x axis to time and keeps the zoom; the view follows the playhead. Click a plot to move the playhead.",
            )
            .clicked()
        {
            self.toggle_playback();
        }
        let mut speed = self.playback.speed;
        egui::ComboBox::from_id_salt("speed")
            .width(60.0)
            .selected_text(speed_label(speed))
            .show_ui(ui, |ui| {
                for s in SPEEDS {
                    ui.selectable_value(&mut speed, s, speed_label(s));
                }
            })
            .response
            .on_hover_text("Playback speed");
        self.playback.speed = speed;
        if let Some(x) = self.playback.x
            && self.settings.axis == XAxis::Time
        {
            ui.monospace(format!("{x:.2} s"));
        }
    }

    /// Start or pause the playback. Starting switches the x axis to time and
    /// keeps the visible part of the run.
    pub(crate) fn toggle_playback(&mut self) {
        if self.playback.playing {
            self.playback.playing = false;
            return;
        }
        let Some((start, end)) = self.time_range() else {
            return;
        };
        let mut view = self.view_x;
        if self.settings.axis == XAxis::Distance {
            view = self.view_x.and_then(|v| {
                self.reference_run()
                    .and_then(|r| distance_view_to_time(v, r))
            });
            self.settings.axis = XAxis::Time;
            self.hover_x = None;
            self.view_x = view;
            match view {
                Some(v) => self.zoom_to = Some(v),
                None => self.reset_view = true,
            }
        }
        let (lo, hi) = view.unwrap_or((start, end));
        // Resume from the playhead if it is in view and not at the end;
        // otherwise start at the left edge of the view.
        let x = match self.playback.x {
            Some(x) if x >= lo && x <= hi && x < end => x,
            _ => lo.max(start),
        };
        self.playback.x = Some(x);
        self.playback.playing = true;
    }

    /// Move the playhead by the frame time; turn the page of the view when
    /// needed. Called once per frame before the plots are drawn.
    pub(crate) fn advance_playback(&mut self, ctx: &egui::Context) {
        if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            self.toggle_playback();
        }
        if !self.playback.playing {
            return;
        }
        let (Some(x), Some((_, end)), XAxis::Time) =
            (self.playback.x, self.time_range(), self.settings.axis)
        else {
            self.playback.playing = false;
            return;
        };
        let dt = f64::from(ctx.input(|i| i.stable_dt)).min(MAX_STEP_S);
        let x = (x + dt * self.playback.speed).min(end);
        self.playback.x = Some(x);
        if x >= end {
            self.playback.playing = false;
        }
        if self.zoom_to.is_none()
            && !self.reset_view
            && let Some(view) = self.view_x
            && let Some(next) = follow_view(view, x)
        {
            self.zoom_to = Some(next);
        }
        ctx.request_repaint();
    }

    /// Time axis range covering every shown run.
    fn time_range(&self) -> Option<(f64, f64)> {
        self.shown_runs()
            .iter()
            .filter_map(|s| {
                let xs = x_axis(s.run, XAxis::Time);
                Some((*xs.first()?, *xs.last()?))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// The run the time delta and the corners are measured on.
    fn reference_run(&self) -> Option<&Run> {
        let runs = self.shown_runs();
        let i = delta_reference(&runs)?;
        Some(runs[i].run)
    }
}

fn speed_label(s: f64) -> String {
    format!("{s}×")
}

/// New view for playhead `x` in `view`: the same width, turned a page when
/// `x` passed [`PAGE_AT`] of the width or lies outside the view. `None`
/// keeps the view.
pub(crate) fn follow_view(view: (f64, f64), x: f64) -> Option<(f64, f64)> {
    let (lo, hi) = view;
    let w = hi - lo;
    if w <= 0.0 || (x >= lo && x <= lo + PAGE_AT * w) {
        return None;
    }
    let lo = x - PAGE_TO * w;
    Some((lo, lo + w))
}

/// Time range of the reference run that covers the distance range `view`.
/// Ends past the distance driven are clamped to it.
pub(crate) fn distance_view_to_time(view: (f64, f64), reference: &Run) -> Option<(f64, f64)> {
    let (first, last) = (*reference.x_dist.first()?, *reference.x_dist.last()?);
    let at = |d: f64| time_at_distance(&reference.x_dist, &reference.x_time, d.clamp(first, last));
    let (a, b) = (at(view.0)?, at(view.1)?);
    (b > a).then_some((a, b))
}
