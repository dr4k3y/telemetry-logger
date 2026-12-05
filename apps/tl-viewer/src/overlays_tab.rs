//! "Overlays" tab of the settings window: the in-game time delta overlay.
//!
//! The overlay itself is a separate program (`tl-overlay`) started by the
//! logger; this tab edits its settings, and can show it for placing it on
//! the screen (dragged with the mouse) or for testing.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Stroke, StrokeKind};
use tl_settings::Config;
use tl_settings::overlay_config::{
    BAR_RANGE_S, DeltaOverlay, OPACITY_RANGE, ReferenceMode, SCALE_RANGE, fractions, place,
};
use tl_win::overlay::{Monitor, monitors};

use crate::settings::form_grid;

/// How often the position is read back from the settings file while the
/// overlay is being dragged into place.
const EDIT_RELOAD: Duration = Duration::from_millis(500);
/// Width of the screen thumbnail.
const THUMB_WIDTH: f32 = 300.0;

/// What the tab asks the settings window to do.
pub enum Action {
    None,
    /// Save, then show the overlay with sample values.
    SaveAndPreview,
    /// Start or stop dragging the overlay into place.
    ToggleEdit,
}

pub struct OverlaysTab {
    /// Description of the chosen reference recording (loaded in the background).
    file_info: Option<(PathBuf, String)>,
    file_rx: Option<(PathBuf, Receiver<String>)>,
    /// When the overlay's edit mode was started, and the last reload.
    editing: Option<Instant>,
    monitors: Vec<Monitor>,
}

impl OverlaysTab {
    pub fn new() -> Self {
        Self {
            file_info: None,
            file_rx: None,
            editing: None,
            monitors: Vec::new(),
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn set_editing(&mut self, on: bool) {
        self.editing = on.then(Instant::now);
    }

    /// Called when the window opens.
    pub fn refresh(&mut self) {
        self.monitors = monitors();
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        d: &mut DeltaOverlay,
        settings_path: &Path,
        recordings_dir: &Path,
    ) -> Action {
        self.follow_edit(ui.ctx(), d, settings_path);

        ui.heading("Time delta");
        ui.checkbox(&mut d.enabled, "Show the time delta in the game");
        ui.small(
            "Shown while driving, over the game in windowed or borderless mode (not in exclusive \
             fullscreen). Started by the logger; nothing is injected into the game.",
        );

        self.reference(ui, d, recordings_dir);
        Self::show_options(ui, d);
        self.placement(ui, d);
        self.buttons(ui)
    }

    /// Which recording the delta is compared with.
    fn reference(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay, recordings_dir: &Path) {
        ui.add_space(6.0);
        ui.label(RichText::new("Reference").strong());
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::Session,
            "Best run of the current session",
        );
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::File,
            "Best run of a saved recording",
        );
        if d.reference == ReferenceMode::File {
            self.file_row(ui, d, recordings_dir);
        }
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::Folder,
            "Fastest run of the stage among the recordings in the folder",
        );
        ui.small(
            "A recording is used only on its own stage or track. When you beat the reference, \
             your new best run becomes the reference.",
        );
    }

    /// What the overlay shows: the bar, the times and the result.
    fn show_options(ui: &mut egui::Ui, d: &mut DeltaOverlay) {
        ui.add_space(6.0);
        ui.label(RichText::new("Show").strong());
        form_grid("overlay_show").show(ui, |ui| {
            ui.checkbox(&mut d.show_bar, "Delta bar");
            ui.add_enabled(
                d.show_bar,
                egui::DragValue::new(&mut d.bar_range_s)
                    .range(BAR_RANGE_S)
                    .speed(0.05)
                    .prefix("± ")
                    .suffix(" s full scale"),
            );
            ui.end_row();
            ui.checkbox(&mut d.show_reference, "Reference time and source");
            ui.end_row();
            ui.checkbox(&mut d.show_predicted, "Predicted time");
            ui.end_row();
            ui.checkbox(&mut d.show_final, "Result at the finish");
            ui.end_row();
        });
    }

    /// Monitor, position, size and opacity of the overlay.
    fn placement(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay) {
        ui.add_space(6.0);
        ui.label(RichText::new("Position and look").strong());
        form_grid("overlay_look").show(ui, |ui| {
            ui.label("Monitor");
            let label = |i: usize, m: &Monitor| {
                format!(
                    "{}{}  {}x{}",
                    i + 1,
                    if m.primary { " (primary)" } else { "" },
                    m.rect.width(),
                    m.rect.height()
                )
            };
            let current = self
                .monitors
                .get(d.monitor)
                .map_or(format!("{} (not connected)", d.monitor + 1), |m| {
                    label(d.monitor, m)
                });
            egui::ComboBox::from_id_salt("overlay_monitor")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (i, m) in self.monitors.iter().enumerate() {
                        ui.selectable_value(&mut d.monitor, i, label(i, m));
                    }
                });
            ui.end_row();

            ui.label("Position");
            ui.horizontal(|ui| {
                let mut x = d.x * 100.0;
                let mut y = d.y * 100.0;
                ui.add(
                    egui::DragValue::new(&mut x)
                        .range(0.0..=100.0)
                        .speed(0.5)
                        .prefix("X ")
                        .suffix(" %"),
                );
                ui.add(
                    egui::DragValue::new(&mut y)
                        .range(0.0..=100.0)
                        .speed(0.5)
                        .prefix("Y ")
                        .suffix(" %"),
                );
                d.x = x / 100.0;
                d.y = y / 100.0;
            });
            ui.end_row();

            ui.label("");
            ui.horizontal(|ui| {
                for (text, x, y) in [
                    ("Top left", 0.0, 0.0),
                    ("Top", 0.5, 0.0),
                    ("Top right", 1.0, 0.0),
                    ("Bottom left", 0.0, 1.0),
                    ("Bottom", 0.5, 1.0),
                    ("Bottom right", 1.0, 1.0),
                ] {
                    if ui.small_button(text).clicked() {
                        d.x = x;
                        d.y = y;
                    }
                }
            });
            ui.end_row();

            ui.label("");
            self.thumbnail(ui, d);
            ui.end_row();

            ui.label("Size");
            ui.add(
                egui::Slider::new(&mut d.scale, SCALE_RANGE)
                    .step_by(0.05)
                    .suffix("x"),
            );
            ui.end_row();

            ui.label("Opacity");
            let mut pct = d.opacity * 100.0;
            ui.add(
                egui::Slider::new(
                    &mut pct,
                    OPACITY_RANGE.start() * 100.0..=OPACITY_RANGE.end() * 100.0,
                )
                .suffix(" %"),
            );
            d.opacity = pct / 100.0;
            ui.end_row();
        });
    }

    /// Buttons to place the overlay on screen and to test it.
    fn buttons(&self, ui: &mut egui::Ui) -> Action {
        let mut action = Action::None;
        ui.horizontal(|ui| {
            let text = if self.is_editing() {
                RichText::new("Done positioning").color(Color32::from_rgb(0xff, 0xc8, 0x3a))
            } else {
                RichText::new("Position on screen...")
            };
            if ui
                .button(text)
                .on_hover_text(
                    "Shows the overlay with a frame: drag it anywhere on any monitor, Ctrl + mouse \
                     wheel changes its size, Enter or this button ends. The position is saved at once.",
                )
                .clicked()
            {
                action = Action::ToggleEdit;
            }
            if ui
                .button("Save and show test overlay")
                .on_hover_text("Saves the settings and shows the overlay with sample values for 10 s")
                .clicked()
            {
                action = Action::SaveAndPreview;
            }
        });
        action
    }

    /// While the overlay is dragged into place, it saves its position:
    /// read it back, so Save does not overwrite it with old values.
    fn follow_edit(&mut self, ctx: &egui::Context, d: &mut DeltaOverlay, path: &Path) {
        let Some(last) = self.editing else { return };
        ctx.request_repaint_after(EDIT_RELOAD);
        if last.elapsed() < EDIT_RELOAD {
            return;
        }
        self.editing = Some(Instant::now());
        if let Ok(c) = Config::load(path) {
            let saved = c.overlays.delta;
            d.monitor = saved.monitor;
            d.x = saved.x;
            d.y = saved.y;
            d.scale = saved.scale;
        }
    }

    fn file_row(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay, recordings_dir: &Path) {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let mut text = d
                .reference_file
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(300.0)
                        .hint_text("recording (.tlr)"),
                )
                .changed()
            {
                let t = text.trim();
                d.reference_file = (!t.is_empty()).then(|| PathBuf::from(t));
            }
            if ui.button("Browse...").clicked() {
                let start = d
                    .reference_file
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map_or_else(|| recordings_dir.to_path_buf(), Path::to_path_buf);
                if let Some(p) = rfd::FileDialog::new()
                    .set_title("Reference recording")
                    .add_filter("Telemetry recording", &["tlr"])
                    .set_directory(start)
                    .pick_file()
                {
                    d.reference_file = Some(p);
                }
            }
        });
        if let Some(path) = &d.reference_file {
            let info = self.file_info(ui.ctx(), path);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                ui.small(info);
            });
        }
    }

    /// Stage and best time of the reference recording (read in the background).
    fn file_info(&mut self, ctx: &egui::Context, path: &Path) -> String {
        if let Some((p, info)) = &self.file_info
            && p == path
        {
            return info.clone();
        }
        if let Some((p, rx)) = &self.file_rx
            && p == path
        {
            return match rx.try_recv() {
                Ok(info) => {
                    self.file_info = Some((path.to_path_buf(), info.clone()));
                    self.file_rx = None;
                    info
                }
                Err(_) => "Reading...".into(),
            };
        }
        let (tx, rx) = channel();
        let (p, ctx) = (path.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(describe(&p));
            ctx.request_repaint();
        });
        self.file_rx = Some((path.to_path_buf(), rx));
        "Reading...".into()
    }

    /// Screen thumbnail with the overlay; drag the rectangle to move it.
    fn thumbnail(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay) {
        let Some(m) = self
            .monitors
            .get(d.monitor)
            .or(self.monitors.first())
            .copied()
        else {
            ui.weak("No monitor found");
            return;
        };
        let area = (0, 0, m.rect.width(), m.rect.height());
        let (uw, uh) = d.size_units();
        let px = d.scale * m.dpi as f32 / 96.0;
        let size = ((uw * px).round() as i32, (uh * px).round() as i32);
        let k = THUMB_WIDTH / m.rect.width().max(1) as f32;
        let thumb = egui::vec2(THUMB_WIDTH, m.rect.height() as f32 * k);
        let (resp, painter) = ui.allocate_painter(thumb, Sense::drag());
        let screen = resp.rect;
        painter.rect_filled(screen, 2.0, Color32::from_gray(30));
        painter.rect_stroke(
            screen,
            2.0,
            Stroke::new(1.0, Color32::from_gray(90)),
            StrokeKind::Inside,
        );
        let (x, y) = place(area, size, d.x, d.y);
        let mut r = egui::Rect::from_min_size(
            screen.min + egui::vec2(x as f32 * k, y as f32 * k),
            egui::vec2(size.0 as f32 * k, size.1 as f32 * k),
        );
        if resp.dragged() {
            r = r.translate(resp.drag_delta());
            let pos = ((r.min.x - screen.min.x) / k, (r.min.y - screen.min.y) / k);
            let (fx, fy) = fractions(area, size, (pos.0.round() as i32, pos.1.round() as i32));
            d.x = fx;
            d.y = fy;
        }
        painter.rect_filled(r, 2.0, Color32::from_rgb(0x3c, 0xc8, 0x6e));
        resp.on_hover_text("Drag the green box to move the overlay on this monitor");
    }
}

/// One line about a reference recording: stage and best finished run.
fn describe(path: &Path) -> String {
    match tl_games::open_recording(path, &[]) {
        Ok((rec, _)) => {
            let stage = rec.stage().unwrap_or_else(|| "unknown stage".into());
            match tl_live::best_finished_run(&rec) {
                Some(run) => format!(
                    "{stage}: best {:.3} s ({} {} of {})",
                    run.stage_time,
                    tl_games::get(rec.game())
                        .map_or("run", |g| g.decoder.run_noun())
                        .to_lowercase(),
                    run.index + 1,
                    rec.runs.len()
                ),
                None => format!("{stage}: no finished run, so the session's best is used"),
            }
        }
        Err(e) => format!("{e:#}"),
    }
}

/// The reference file must exist when it is chosen.
pub fn validate(d: &DeltaOverlay) -> Result<(), String> {
    if d.reference == ReferenceMode::File {
        match &d.reference_file {
            None => return Err("Choose a recording as the reference (Overlays).".into()),
            Some(p) if !p.is_file() => {
                return Err(format!("Reference recording not found: {}", p.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Default settings of the tab (the others are kept).
pub fn defaults(c: &mut Config) {
    c.overlays = Default::default();
}
