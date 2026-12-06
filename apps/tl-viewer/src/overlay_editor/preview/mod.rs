//! Preview data for the editor: animated sample values, or the values of a
//! recording at a cursor time.
//!
//! [`RecordingValues`] answers the builder's [`Values`] questions from
//! decoded columns of one recording. Which channels a widget needs, and
//! decoding them, happens on background threads (`loader`); nothing is
//! decoded on the UI thread.
//!
//! Only the channels of the recording's channel page can be shown: the
//! physics page for ACR and the telemetry page for LMU. Channels of other
//! pages (ACR graphics and static), other games' channels and timing values
//! have no data and show as missing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use tl_analysis::{Channel, ChannelSource};
use tl_widgets::{SampleValues, Source, Values, Widget};

use self::loader::Msg;
use super::picker::formula_text;
use super::recording_values::RecordingValues;

mod loader;

/// Redraw interval while a recording plays.
const PLAY_REPAINT: Duration = Duration::from_millis(33);
/// Playback speeds offered.
const SPEEDS: [(f64, &str); 3] = [(0.5, "0.5x"), (1.0, "1x"), (2.0, "2x")];
const ERROR: egui::Color32 = egui::Color32::from_rgb(0xff, 0x70, 0x70);

// ---------------------------------------------------------------------------
// Pure helpers

/// Why `source` has no data in a recording of `game`.
fn no_data_reason(source: &Source, game: &str) -> &'static str {
    match source {
        Source::Timing(_) => "timing values are not available from a recording",
        Source::Channel { game: g, .. } if g != game => "belongs to another game",
        _ => "not on the recording's channel page",
    }
}

/// Cursor after `dt` seconds of playback at `speed`, and whether it reached
/// `end`.
fn advance(cursor: f64, dt: f64, speed: f64, end: f64) -> (f64, bool) {
    let next = cursor + dt * speed;
    if next >= end {
        (end, true)
    } else {
        (next, false)
    }
}

/// `m:ss.s`.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let m = (s / 60.0).floor();
    format!("{m:.0}:{:04.1}", s - m * 60.0)
}

/// A recording loaded for the preview.
struct Loaded {
    name: String,
    game: &'static tl_games::Game,
    channels: Vec<Channel>,
    source: ChannelSource,
    values: RecordingValues,
    /// Channels being decoded.
    pending: HashSet<String>,
    /// Channels that could not be decoded (not asked for again).
    failed: HashSet<String>,
}

impl Loaded {
    /// Takes over the widget: resolves its sources and sees which channels
    /// are still to decode.
    fn set_widget(&mut self, w: &Widget) {
        let (game, decoder, channels) = (self.game.id, self.game.decoder, &self.channels);
        self.values.set_widget(w, &|s| {
            s.find_channel(game, &|c| decoder.common_channel(c), channels)
                .map(|c| c.name.clone())
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Data {
    Sample,
    Recording,
}

/// The editor's preview data: sample values or a recording, and the
/// playback controls.
pub struct Preview {
    sample: SampleValues,
    data: Data,
    rec: Option<Loaded>,
    /// The file being opened.
    loading: Option<PathBuf>,
    error: Option<String>,
    /// Counts the files picked: messages of an older one are dropped.
    generation: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Folder of the last recording picked.
    last_dir: Option<PathBuf>,
    /// The widget changed since the recording's values were made.
    widget_changed: bool,
    cursor: f64,
    playing: bool,
    speed: usize,
    last_tick: Option<Instant>,
}

impl Preview {
    pub fn new(widget: &Widget) -> Self {
        let (tx, rx) = channel();
        Self {
            sample: SampleValues::new(widget),
            data: Data::Sample,
            rec: None,
            loading: None,
            error: None,
            generation: 0,
            tx,
            rx,
            last_dir: None,
            widget_changed: false,
            cursor: 0.0,
            playing: false,
            speed: 1,
            last_tick: None,
        }
    }

    /// The widget was edited: make new values for it.
    pub fn rebuild(&mut self, widget: &Widget) {
        self.sample = SampleValues::new(widget);
        self.widget_changed = true;
    }

    fn showing_recording(&self) -> bool {
        self.data == Data::Recording && self.rec.is_some()
    }

    /// Whether sample values (which change with time) are shown.
    pub fn shows_sample(&self) -> bool {
        !self.showing_recording()
    }

    /// The values to draw the widget with.
    pub fn values(&self) -> &dyn Values {
        match &self.rec {
            Some(r) if self.data == Data::Recording => &r.values,
            _ => &self.sample,
        }
    }

    /// Time of the values in seconds (for blinking lights).
    pub fn time(&self) -> f64 {
        if self.showing_recording() {
            self.cursor
        } else {
            self.sample.time()
        }
    }

    /// One frame: takes the messages of the background threads, moves the
    /// playback on and sets the values. `elapsed` is the editor's running
    /// time (for the sample values). Returns the game of a recording that
    /// has just been loaded.
    pub fn tick(&mut self, ctx: &egui::Context, widget: &Widget, elapsed: f64) -> Option<String> {
        let game = self.poll(ctx, widget);
        if std::mem::take(&mut self.widget_changed)
            && let Some(rec) = &mut self.rec
        {
            rec.set_widget(widget);
            self.request_missing(ctx);
        }
        if self.showing_recording() {
            let now = Instant::now();
            if let Some(rec) = &mut self.rec {
                if self.playing {
                    let dt = self
                        .last_tick
                        .map_or(0.0, |l| now.duration_since(l).as_secs_f64());
                    let (_, end) = rec.values.span();
                    let (c, done) = advance(self.cursor, dt, SPEEDS[self.speed].0, end);
                    self.cursor = c;
                    if done {
                        self.playing = false;
                    } else {
                        ctx.request_repaint_after(PLAY_REPAINT);
                    }
                }
                rec.values.set_cursor(self.cursor);
                self.cursor = rec.values.cursor();
            }
            self.last_tick = Some(now);
        } else {
            self.last_tick = None;
            self.sample.set_time(elapsed);
        }
        game
    }

    /// Asks for a recording and starts opening it.
    fn pick(&mut self, ctx: &egui::Context, settings_path: &Path, widget: &Widget) {
        let start = self
            .last_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| crate::files::existing_configured_dir(settings_path));
        let mut dialog = rfd::FileDialog::new()
            .set_title("Preview recording")
            .add_filter("Telemetry recording", &["tlr"]);
        if let Some(d) = start {
            dialog = dialog.set_directory(d);
        }
        if let Some(p) = dialog.pick_file() {
            self.load(ctx, p, widget);
        }
    }

    /// "Preview data" choice for the top bar.
    pub fn source_combo(&mut self, ui: &mut egui::Ui, settings_path: &Path, widget: &Widget) {
        ui.label("Preview data");
        let text = match &self.rec {
            Some(r) if self.data == Data::Recording => format!("Recording: {}", r.name),
            _ => "Sample values".to_string(),
        };
        let mut pick = false;
        egui::ComboBox::from_id_salt("oe_preview_data")
            .selected_text(text)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.data == Data::Sample, "Sample values")
                    .clicked()
                {
                    self.data = Data::Sample;
                    self.playing = false;
                }
                if let Some(r) = &self.rec
                    && ui
                        .selectable_label(
                            self.data == Data::Recording,
                            format!("Recording: {}", r.name),
                        )
                        .clicked()
                {
                    self.data = Data::Recording;
                }
                if ui.selectable_label(false, "Recording...").clicked() {
                    pick = true;
                }
            })
            .response
            .on_hover_text("Animated sample values, or the values of a recording");
        if pick {
            self.pick(ui.ctx(), settings_path, widget);
        }
    }

    /// Whether the bar under the canvas has anything to show.
    pub fn has_bar(&self) -> bool {
        self.showing_recording() || self.loading.is_some() || self.error.is_some()
    }

    /// Playback controls and the state of the recording.
    pub fn bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(path) = &self.loading {
                ui.spinner();
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                ui.label(format!("Loading {name}..."));
            }
            if let Some(e) = &self.error {
                ui.colored_label(ERROR, e);
            }
        });
        if !self.showing_recording() {
            return;
        }
        let Some(rec) = &self.rec else { return };
        let (start, end) = rec.values.span();
        let mut cursor = self.cursor;
        let mut play = false;
        let mut seeked = false;
        let mut speed = self.speed;
        ui.horizontal(|ui| {
            let playing = self.playing;
            if ui
                .button(if playing { "Pause" } else { "Play" })
                .on_hover_text("Plays the recording in real time")
                .clicked()
            {
                play = true;
            }
            egui::ComboBox::from_id_salt("oe_preview_speed")
                .selected_text(SPEEDS[speed].1)
                .width(50.0)
                .show_ui(ui, |ui| {
                    for (i, (_, label)) in SPEEDS.iter().enumerate() {
                        ui.selectable_value(&mut speed, i, *label);
                    }
                });
            let label = format!("{} / {}", clock(cursor - start), clock(end - start));
            let room = (ui.available_width() - 150.0).max(80.0);
            ui.spacing_mut().slider_width = room;
            seeked = ui
                .add_enabled(
                    end > start,
                    egui::Slider::new(&mut cursor, start..=end).show_value(false),
                )
                .changed();
            ui.label(RichText::new(label).monospace());
        });
        ui.horizontal(|ui| {
            ui.weak(format!("{} - {}", tl_games::name(rec.game.id), rec.name));
            let missing = rec.values.unresolved();
            if !missing.is_empty() {
                let total = rec.values.leaf_count();
                let text = format!("{} of {total} sources have no data", missing.len());
                let hover: Vec<String> = missing
                    .iter()
                    .map(|s| format!("{}: {}", formula_text(s), no_data_reason(s, rec.game.id)))
                    .collect();
                ui.label(RichText::new(text).color(egui::Color32::YELLOW))
                    .on_hover_text(hover.join("\n"));
            }
            if !rec.pending.is_empty() {
                ui.spinner();
                ui.weak("Decoding...");
            }
        });
        self.speed = speed;
        if seeked {
            self.cursor = cursor;
            self.last_tick = None;
        }
        if play {
            if self.playing {
                self.playing = false;
            } else {
                if self.cursor >= end {
                    self.cursor = start;
                }
                self.playing = true;
                self.last_tick = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tl_analysis::CommonChannel;

    use super::*;

    #[test]
    fn playback_stops_at_the_end() {
        assert_eq!(advance(1.0, 0.5, 2.0, 10.0), (2.0, false));
        assert_eq!(advance(9.5, 0.5, 2.0, 10.0), (10.0, true));
        assert_eq!(advance(10.0, 0.0, 1.0, 10.0), (10.0, true));
    }

    #[test]
    fn clocks_read_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(75.25), "1:15.2");
        assert_eq!(clock(-3.0), "0:00.0");
    }

    #[test]
    fn common_channels_of_the_games_are_on_the_recorded_page() {
        // The recording's channel list is the page the logger records at a
        // reduced rate (`record_rate`): physics for ACR, telemetry for LMU.
        // Every common channel a game maps must live there; the rest of the
        // game's live channels (ACR graphics and static pages) cannot be
        // previewed from a recording.
        for g in tl_games::GAMES {
            let page = g.record_rate.expect("a recorded page").page;
            let live = g.decoder.live_channels();
            for c in CommonChannel::ALL {
                let Some(name) = g.decoder.common_channel(c) else {
                    continue;
                };
                let ch = live
                    .iter()
                    .find(|l| l.name == name)
                    .unwrap_or_else(|| panic!("{} {c:?} {name}", g.id));
                assert_eq!(ch.page, page, "{} {c:?} {name}", g.id);
            }
        }
    }
}
