//! Real-time playback: a playhead moves along the time axis at the speed the
//! runs were driven (or faster/slower). The cursor values and the cars on the
//! maps follow it. It works at any zoom: the playhead stays at a fixed place
//! in the view, and the view scrolls under it, keeping its width.

use std::time::Duration;

use eframe::egui;
use tl_analysis::Run;
use tl_analysis::series::time_at_distance;

use crate::plots::delta_reference;
use crate::theme::icons;
use crate::ui_common::icon_text_button;
use crate::{Viewer, XAxis, x_axis};

/// Playback speeds offered in the selector.
const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
/// Place of the playhead in the view, as a fraction of its width from the
/// left (the middle).
pub(crate) const PLAYHEAD_AT: f64 = 0.5;
/// Longest frame step (s): a stalled frame does not make the playhead jump.
const MAX_STEP_S: f64 = 0.1;
/// Repaint interval while playing. 12 ms is shorter than a 60 Hz frame
/// (16.7 ms) on purpose, so a 60 Hz monitor still gets every frame. Faster
/// monitors get about 60 to 80 frames per second instead of their full rate.
const PLAYBACK_FRAME: Duration = Duration::from_millis(12);

/// Playback state.
pub(crate) struct Playback {
    pub(crate) playing: bool,
    /// Playhead on the time axis (s); kept while paused.
    pub(crate) x: Option<f64>,
    pub(crate) speed: f64,
    /// Time of the frame the playhead last moved, from egui's input time (s).
    /// `None` until the first playing frame.
    pub(crate) last_time: Option<f64>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            playing: false,
            x: None,
            speed: 1.0,
            last_time: None,
        }
    }
}

impl Viewer {
    /// Play/Pause button, speed and playhead time, shown above the plots.
    pub(crate) fn playback_controls(&mut self, ui: &mut egui::Ui) {
        let button = if self.playback.playing {
            icon_text_button(icons::PAUSE, "Pause")
        } else {
            icon_text_button(icons::PLAY, "Play")
        };
        if ui
            .add(button)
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
        self.playback.last_time = None;
        self.playback.playing = true;
    }

    /// Move the playhead by the frame time and scroll the view with it.
    /// Called once per frame before the plots are drawn.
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
        // `stable_dt` is not used: with `request_repaint_after` it becomes the
        // monitor's frame time, which would make playback too slow.
        let now = ctx.input(|i| i.time);
        let dt = step_dt(self.playback.last_time, now);
        self.playback.last_time = Some(now);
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
        ctx.request_repaint_after(PLAYBACK_FRAME);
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

/// Real time (s) since the last playing frame, clamped to [`MAX_STEP_S`].
/// Zero on the first frame, and for a time that goes backwards.
fn step_dt(last: Option<f64>, now: f64) -> f64 {
    match last {
        None => 0.0,
        Some(last) => (now - last).clamp(0.0, MAX_STEP_S),
    }
}

/// View of the same width as `view` with playhead `x` at [`PLAYHEAD_AT`].
/// Scrolling a little every frame keeps the animation smooth (a page turn
/// made the close-up map jump). `None` for an empty view.
pub(crate) fn follow_view(view: (f64, f64), x: f64) -> Option<(f64, f64)> {
    let w = view.1 - view.0;
    if w <= 0.0 {
        return None;
    }
    let lo = x - PLAYHEAD_AT * w;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_dt_is_zero_without_last_time() {
        assert_eq!(step_dt(None, 5.0), 0.0);
    }

    #[test]
    fn step_dt_is_the_frame_time_for_a_normal_frame() {
        let step = step_dt(Some(1.0), 1.0 + 1.0 / 60.0);
        assert!((step - 1.0 / 60.0).abs() < 1e-9, "step {step}");
    }

    #[test]
    fn step_dt_is_capped_after_a_stall() {
        assert_eq!(step_dt(Some(0.0), 2.0), MAX_STEP_S);
    }

    #[test]
    fn step_dt_is_zero_when_time_goes_backwards() {
        assert_eq!(step_dt(Some(2.0), 1.0), 0.0);
    }
}
