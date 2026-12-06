//! Settings window: edits the logger configuration (the same file the tray
//! logger and the overlay read) and tells them to reload it. Two tabs:
//! General (recording) and Overlays (in-game overlays).

use std::path::PathBuf;
use std::process::Command;

use eframe::egui::{self, Color32, RichText};
use tl_capture::output::check_writable;
use tl_settings::Config;
use tl_settings::config::ZSTD_LEVEL_RANGE;
use tl_settings::overlay_config::CustomWidgetConfig;
use tl_settings::overlay_exe;
use tl_win::ui::NamedEvent;

use crate::overlays_tab::{self, Action, OverlaysTab};
use crate::trim::{self, Trimmer};

/// Width of the label column, the same in every section.
pub(crate) const LABEL_WIDTH: f32 = 170.0;

/// A two-column grid for label and control rows, the same in every section.
pub(crate) fn form_grid(id: impl egui::AsIdSalt) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([12.0, 6.0])
        .min_col_width(LABEL_WIDTH)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Overlays,
}

/// A line under the buttons: a result, or a problem.
enum Message {
    Info(String),
    Error(String),
}

pub struct SettingsWindow {
    open: bool,
    path: PathBuf,
    draft: Config,
    dir_text: String,
    message: Option<Message>,
    tab: Tab,
    overlays: OverlaysTab,
    /// The trim confirmation is shown under the recordings settings.
    confirm_trim: bool,
    /// A trim job that has not been reported yet.
    trimmer: Option<Trimmer>,
    /// The last request of the Overlays tab to open the overlay editor
    /// (`None` inside: a new widget); see [`Self::take_editor_request`].
    editor_request: Option<Option<u32>>,
}

/// What the window did this frame.
pub enum Outcome {
    None,
    /// Settings were saved; the recordings folder changed from `old` to `new`.
    Saved {
        old: PathBuf,
        new: PathBuf,
    },
    /// A trim job finished; `changed` lists the recordings it trimmed or deleted.
    Trimmed {
        changed: Vec<PathBuf>,
    },
}

impl SettingsWindow {
    pub fn new() -> Self {
        Self {
            open: false,
            path: Config::default_path(),
            draft: Config::default(),
            dir_text: String::new(),
            message: None,
            tab: Tab::General,
            overlays: OverlaysTab::new(),
            confirm_trim: false,
            trimmer: None,
            editor_request: None,
        }
    }

    /// The overlay editor the Overlays tab asked for since the last call:
    /// the widget to edit (a copy from the draft, so copies that are not
    /// saved yet work; `None` for a new widget) and a free id for a new
    /// widget.
    pub fn take_editor_request(&mut self) -> Option<(Option<tl_widgets::Widget>, u32)> {
        let request = self.editor_request.take()?;
        let widget =
            request.and_then(|id| self.draft.overlays.widget(id).map(|c| c.widget.clone()));
        let in_file = Config::load(&self.path)
            .map(|c| c.overlays.next_widget_id())
            .unwrap_or(1);
        Some((widget, self.draft.overlays.next_widget_id().max(in_file)))
    }

    /// Take widget `id` as the overlay editor saved it from the settings
    /// file into the draft. Every other unsaved change of the draft stays;
    /// of this widget only the widget part is replaced (not the enabled
    /// switch, placement and opacity). Harmless when the window is closed:
    /// it reads the file when it opens.
    pub fn reload_widget(&mut self, id: u32) {
        if !self.open {
            return;
        }
        match Config::load(&self.path) {
            Ok(c) => merge_reloaded(&mut self.draft.overlays.widgets, &c.overlays.widgets, id),
            Err(e) => self.message = Some(Message::Error(format!("{e:#}"))),
        }
    }

    /// The settings file the window edits.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Open the window with the settings currently on disk.
    pub fn open(&mut self) {
        self.message = None;
        match Config::load(&self.path) {
            Ok(c) => self.set_draft(c),
            Err(e) => {
                self.set_draft(Config::default());
                self.message = Some(Message::Error(format!("{e:#}\nShowing the defaults.")));
            }
        }
        self.overlays.refresh();
        self.open = true;
    }

    /// Open the Overlays tab with `path` chosen as the reference recording
    /// (saved only with Save).
    pub fn open_overlay_reference(&mut self, path: PathBuf) {
        self.open();
        self.tab = Tab::Overlays;
        let d = &mut self.draft.overlays.delta;
        d.reference = tl_settings::overlay_config::ReferenceMode::File;
        d.reference_file = Some(path);
        self.message = Some(Message::Info("Reference chosen; Save to use it.".into()));
    }

    fn set_draft(&mut self, c: Config) {
        self.dir_text = c.output.dir.display().to_string();
        self.draft = c;
    }

    /// The `(game id, car)` of the recordings open in the viewer, offered
    /// in "Steering lock per car".
    pub fn set_open_cars(&mut self, cars: impl IntoIterator<Item = (String, String)>) {
        self.overlays.set_open_cars(cars);
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let mut outcome = Outcome::None;
        let mut open = self.open;
        let mut close = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                outcome = self.contents(ui, &mut close);
            });
        self.open = open && !close;
        // A finished trim job is reported even when the window is closed, and
        // a frame later if this frame already reports a save.
        if matches!(outcome, Outcome::None) {
            outcome = self.finish_trim();
        }
        outcome
    }

    /// Report a finished trim job once: its result goes to the message line.
    fn finish_trim(&mut self) -> Outcome {
        let Some(trimmer) = &self.trimmer else {
            return Outcome::None;
        };
        let mut p = trimmer.lock();
        if !p.finished {
            return Outcome::None;
        }
        let summary = trim::trim_summary(p.trimmed, p.deleted, p.unchanged, p.failed);
        self.message = Some(match &p.first_error {
            Some(e) if p.failed > 0 => Message::Error(format!("{summary}\nFirst error: {e}")),
            _ => Message::Info(summary),
        });
        let changed = std::mem::take(&mut p.changed);
        drop(p);
        self.trimmer = None;
        Outcome::Trimmed { changed }
    }

    fn contents(&mut self, ui: &mut egui::Ui, close: &mut bool) -> Outcome {
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.tab,
                Tab::General,
                RichText::new("General").strong(),
            );
            ui.selectable_value(
                &mut self.tab,
                Tab::Overlays,
                RichText::new("Overlays").strong(),
            );
        });
        ui.separator();
        let mut outcome = Outcome::None;
        match self.tab {
            Tab::General => self.general(ui),
            Tab::Overlays => {
                let dir = self.recordings_dir();
                let action = egui::ScrollArea::vertical()
                    .max_height(640.0)
                    .show(ui, |ui| {
                        self.overlays
                            .show(ui, &mut self.draft.overlays, &self.path, &dir)
                    })
                    .inner;
                match action {
                    Action::None => {}
                    Action::OpenEditor(id) => self.editor_request = Some(id),
                    Action::SaveAndPreview => {
                        outcome = self.save();
                        if matches!(outcome, Outcome::Saved { .. }) {
                            self.show_overlay(tl_settings::OVERLAY_PREVIEW_EVENT, "--preview");
                        }
                    }
                    Action::ToggleEdit => self.toggle_edit(),
                }
            }
        }

        ui.separator();
        ui.horizontal(|ui| {
            // The window stays open after saving so the confirmation is visible.
            if ui.button(RichText::new("Save").strong()).clicked() {
                outcome = self.save();
            }
            if ui.button("Close").clicked() {
                *close = true;
            }
            if ui
                .button("Defaults")
                .on_hover_text("Fill in the default values of this tab (not saved yet)")
                .clicked()
            {
                match self.tab {
                    Tab::General => {
                        let keep_dir = self.dir_text.clone();
                        let overlays = self.draft.overlays.clone();
                        self.set_draft(Config::default());
                        self.dir_text = keep_dir;
                        self.draft.overlays = overlays;
                    }
                    Tab::Overlays => overlays_tab::defaults(&mut self.draft),
                }
                self.message = match self.tab {
                    Tab::General => None,
                    Tab::Overlays => Some(Message::Info(
                        "Time delta settings reset; your widgets were kept.".into(),
                    )),
                };
            }
        });
        if let Some(message) = &self.message {
            let (color, text) = match message {
                Message::Info(text) => (Color32::LIGHT_GREEN, text),
                Message::Error(text) => (Color32::LIGHT_RED, text),
            };
            ui.colored_label(color, text);
        }
        ui.small(format!("Settings file: {}", self.path.display()));
        outcome
    }

    /// Folder with the recordings (as typed, or the saved one).
    fn recordings_dir(&self) -> PathBuf {
        let typed = PathBuf::from(self.dir_text.trim());
        if typed.as_os_str().is_empty() {
            self.draft.output.dir.clone()
        } else {
            typed
        }
    }

    /// Ask a running overlay to do something (`event`), or start one for it
    /// (`arg`) if none is running.
    fn show_overlay(&mut self, event: &str, arg: &str) {
        match NamedEvent::signal(event) {
            Ok(true) => {}
            _ => match overlay_exe() {
                Some(exe) => {
                    if let Err(e) = Command::new(exe)
                        .arg(arg)
                        .arg("--config")
                        .arg(&self.path)
                        .spawn()
                    {
                        self.message =
                            Some(Message::Error(format!("Cannot start the overlay: {e}")));
                    }
                }
                None => {
                    self.message = Some(Message::Error("tl-overlay.exe is not installed.".into()));
                }
            },
        }
    }

    fn toggle_edit(&mut self) {
        if self.overlays.is_editing() {
            let _ = NamedEvent::signal(tl_settings::OVERLAY_EDIT_END_EVENT);
            self.overlays.set_editing(false);
        } else {
            self.show_overlay(tl_settings::OVERLAY_EDIT_EVENT, "--edit");
            self.overlays.set_editing(true);
            self.message = Some(Message::Info(
                "Drag the overlay with the mouse; Ctrl + wheel changes its size.".into(),
            ));
        }
    }

    fn general(&mut self, ui: &mut egui::Ui) {
        self.output_section(ui);
        ui.separator();
        self.capture_section(ui);
        ui.separator();
        self.games_section(ui);
        self.advanced_section(ui);
    }

    /// Folder, file name and low disk warning.
    fn output_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        ui.heading("Recordings");
        form_grid("settings_output").show(ui, |ui| {
            ui.label("Folder");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(300.0));
                if ui.button("Browse...").clicked()
                    && let Some(dir) = rfd::FileDialog::new()
                        .set_title("Folder for telemetry recordings")
                        .set_directory(&self.dir_text)
                        .pick_folder()
                {
                    self.dir_text = dir.display().to_string();
                }
            });
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut d.output.per_game_subfolders,
                "Separate subfolder per game (ACR, LMU, ...)",
            )
            .on_hover_text(
                "The viewer and Trim recordings look for recordings only in these subfolders.",
            );
            ui.end_row();

            ui.label("File name");
            ui.vertical(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut d.output.file_name_template)
                        .desired_width(300.0),
                );
                ui.small("{date} {time} {game} {car} {track}");
            });
            ui.end_row();

            ui.label("Low disk warning");
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut d.output.min_free_gb)
                        .range(0.0..=1000.0)
                        .speed(0.1)
                        .suffix(" GB free"),
                );
                let running = self.trimmer.is_some();
                if ui
                    .add_enabled(!running, egui::Button::new("Trim recordings..."))
                    .on_hover_text(TRIM_HELP)
                    .clicked()
                {
                    self.confirm_trim = true;
                    self.message = None;
                }
            });
            ui.end_row();
        });

        if self.confirm_trim {
            let dir = self.recordings_dir();
            ui.colored_label(
                Color32::LIGHT_YELLOW,
                format!(
                    "Removes unfinished ACR runs from every recording in the {} subfolders of {}, and deletes recordings without a finished run or complete lap. This cannot be undone.",
                    game_folder_names(),
                    dir.display()
                ),
            );
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Trim").strong()).clicked() {
                    self.confirm_trim = false;
                    let level = self.draft.capture.zstd_level;
                    self.trimmer = Some(Trimmer::start(ui.ctx(), &dir, level));
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_trim = false;
                }
            });
        }
        if let Some(trimmer) = &self.trimmer {
            let (done, total) = {
                let p = trimmer.lock();
                (p.done, p.total)
            };
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Trimming {done}/{total}..."));
            });
        }
    }

    /// Automatic recording and the stop timers.
    fn capture_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        ui.heading("Recording");
        form_grid("settings_capture").show(ui, |ui| {
            ui.label("");
            ui.checkbox(
                &mut d.capture.auto_record,
                "Record automatically while driving",
            );
            ui.end_row();

            ui.label("Stop in menu after");
            ui.add(
                egui::DragValue::new(&mut d.capture.menu_grace_s)
                    .range(1..=600)
                    .suffix(" s"),
            );
            ui.end_row();

            ui.label("Stop when paused after");
            ui.add(
                egui::DragValue::new(&mut d.capture.idle_timeout_s)
                    .range(5..=3600)
                    .suffix(" s"),
            );
            ui.end_row();
        });
    }

    /// Which games are recorded, and their recording rate.
    fn games_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        ui.heading("Games");
        form_grid("settings_games").show(ui, |ui| {
            for g in tl_games::GAMES {
                ui.label("");
                let section = d.games.entry(g.id.to_string()).or_default();
                ui.checkbox(&mut section.enabled, format!("Record {}", g.name));
                ui.end_row();
                if g.decoder.trims_runs() {
                    ui.label("");
                    ui.checkbox(
                        &mut section.discard_unfinished_runs,
                        "Keep only finished runs",
                    )
                    .on_hover_text(DISCARD_HELP);
                    ui.end_row();
                }
                if let Some(rate) = g.record_rate {
                    ui.label(format!("{} {} rate", g.id.to_uppercase(), rate.page));
                    rate_value(ui, g.id, &rate, &mut section.record_rate_hz);
                    ui.end_row();
                }
            }
        });
        ui.small(RATE_HELP);
    }

    /// Compression level and the per-game polling, under a collapsed header.
    fn advanced_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        egui::CollapsingHeader::new("Advanced").show(ui, |ui| {
            form_grid("settings_advanced").show(ui, |ui| {
                ui.label("Compression level");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut d.capture.zstd_level).range(ZSTD_LEVEL_RANGE))
                        .on_hover_text(COMPRESSION_HELP);
                    ui.label(compression_hint(d.capture.zstd_level));
                });
                ui.end_row();
            });
            ui.small(COMPRESSION_HELP);

            // Polling is tuned per game; unchanged values follow the game's defaults.
            for g in tl_games::GAMES {
                let Some(default) = g.polling else { continue };
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{} polling", g.name)).strong());
                ui.small("Trades CPU use against missed physics steps; see the docs folder.");
                let section = d.games.entry(g.id.to_string()).or_default();
                form_grid(("settings_polling", g.id)).show(ui, |ui| {
                    ui.label("Polling period");
                    poll_value(ui, &mut section.poll_period_us, default.period);
                    ui.end_row();
                    ui.label("Sleep after a physics step");
                    poll_value(ui, &mut section.poll_after_frame_us, default.after_step);
                    ui.end_row();
                });
            }
        });
    }

    fn save(&mut self) -> Outcome {
        let dir = PathBuf::from(self.dir_text.trim());
        if dir.as_os_str().is_empty() {
            self.message = Some(Message::Error("Choose a folder for the recordings.".into()));
            return Outcome::None;
        }
        if let Err(e) = check_writable(&dir) {
            self.message = Some(Message::Error(format!(
                "Cannot write to {}: {e}",
                dir.display()
            )));
            return Outcome::None;
        }
        if self.draft.output.file_name_template.trim().is_empty() {
            self.message = Some(Message::Error("The file name must not be empty.".into()));
            return Outcome::None;
        }
        if let Err(e) = overlays_tab::validate(&self.draft.overlays) {
            self.tab = Tab::Overlays;
            self.message = Some(Message::Error(e));
            return Outcome::None;
        }
        let old = Config::load(&self.path)
            .map(|c| c.output.dir)
            .unwrap_or_default();
        self.draft.output.dir = dir.clone();
        if let Err(e) = self.draft.save(&self.path) {
            self.message = Some(Message::Error(format!("{e:#}")));
            return Outcome::None;
        }
        let text = match tl_settings::notify_settings_changed() {
            Ok(true) => {
                "Saved. The logger applied them; a new folder is used from the next recording."
            }
            Ok(false) => "Saved. The logger is not running; it uses them when it starts.",
            Err(_) => "Saved. Restart the logger to apply them.",
        };
        self.message = Some(Message::Info(text.into()));
        Outcome::Saved { old, new: dir }
    }
}

/// Update widget `id` of `draft` from `file`. A widget the draft has keeps
/// its enabled switch, placement and opacity and gets the file's widget
/// part; one it does not have is added as the file has it. A widget the
/// file does not have changes nothing.
fn merge_reloaded(draft: &mut Vec<CustomWidgetConfig>, file: &[CustomWidgetConfig], id: u32) {
    let Some(stored) = file.iter().find(|c| c.widget.id == id) else {
        return;
    };
    match draft.iter_mut().find(|c| c.widget.id == id) {
        Some(mine) => {
            let enabled = mine.widget.enabled;
            mine.widget = stored.widget.clone();
            mine.widget.enabled = enabled;
        }
        None => draft.push(stored.clone()),
    }
}

/// Edit a polling value in µs; `None` (the game's default) is shown as the
/// default and stored as `None` again when set back to it.
fn poll_value(ui: &mut egui::Ui, value: &mut Option<u64>, default: std::time::Duration) {
    let default_us = default.as_micros() as u64;
    let mut v = value.unwrap_or(default_us);
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(&mut v)
                .range(tl_settings::config::POLL_US_RANGE)
                .suffix(" µs"),
        );
        if v == default_us {
            ui.weak("default");
        } else if ui.small_button("Default").clicked() {
            v = default_us;
        }
    });
    *value = (v != default_us).then_some(v);
}

/// Pick the recording rate of a game's fastest page; `None` (the game's
/// default) is stored again when the default is chosen.
fn rate_value(ui: &mut egui::Ui, id: &str, rate: &tl_games::RecordRate, value: &mut Option<u32>) {
    let current = rate.effective(*value).unwrap_or(0);
    let label = |hz: u32| {
        let text = if hz == 0 {
            format!("every frame (~{} Hz)", rate.native_hz)
        } else {
            format!(
                "{hz} Hz (~{:.0} % size)",
                100.0 * f64::from(hz) / f64::from(rate.native_hz)
            )
        };
        if hz == rate.default_hz {
            format!("{text}, default")
        } else {
            text
        }
    };
    let mut chosen = current;
    egui::ComboBox::from_id_salt(("record_rate", id))
        .selected_text(label(current))
        .width(220.0)
        .show_ui(ui, |ui| {
            for &hz in std::iter::once(&0).chain(rate.choices) {
                ui.selectable_value(&mut chosen, hz, label(hz));
            }
        });
    if chosen != current {
        *value = (chosen != rate.default_hz).then_some(chosen);
    }
}

/// Names of the game subfolders, joined for a sentence ("ACR and LMU").
fn game_folder_names() -> String {
    let names: Vec<String> = tl_games::GAMES
        .iter()
        .map(|g| g.id.to_uppercase())
        .collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

const TRIM_HELP: &str = "Remove unfinished runs from every recording in the game subfolders (ACR, LMU) of the folder and delete recordings without a finished run or complete lap.";

const DISCARD_HELP: &str = "When a recording ends, its unfinished runs are removed; a recording without a finished run is deleted. Applies after the current recording.";

const RATE_HELP: &str = "A lower rate makes recordings proportionally smaller. Driver inputs, speed, rpm and suspension travel stay within 0.5 % of the full rate; accelerations, wheel loads and short peaks (impacts, kerbs) lose detail. Applies to new recordings.";

/// Measured with `tl-dev codec-bench` on a 7-minute ACR recording
/// (raw physics ~0.26 MB/s while driving).
const COMPRESSION_HELP: &str = "zstd level 1-19. 1 is recommended: higher levels make files only \
slightly smaller but cost much more CPU while driving. Measured on ACR: 3 = 1 % smaller, \
6 = 2.5 %, 9 = 3 %, 19 = 5 % smaller but 35x slower (~2 % of a CPU core instead of ~0.05 %). \
Applies to new recordings; existing files stay readable.";

/// Short effect of a compression level next to the value.
fn compression_hint(level: i32) -> &'static str {
    match level {
        ..=1 => "fastest (recommended)",
        2..=3 => "~1 % smaller files, slightly more CPU",
        4..=9 => "~3 % smaller files, 3-5x more CPU",
        10..=15 => "~4 % smaller files, 10x+ more CPU",
        _ => "~5 % smaller files, up to 35x more CPU",
    }
}

#[cfg(test)]
mod tests {
    use tl_settings::overlay_config::Placement;
    use tl_widgets::Widget;

    use super::*;

    fn config(id: u32, name: &str, enabled: bool, x: f64, opacity: f32) -> CustomWidgetConfig {
        CustomWidgetConfig {
            widget: Widget {
                id,
                name: name.into(),
                enabled,
                ..Widget::default()
            },
            placement: Placement {
                x,
                ..Placement::default()
            },
            opacity,
        }
    }

    #[test]
    fn reload_replaces_only_the_widget_part() {
        let mut draft = vec![
            config(1, "Draft one", false, 0.2, 0.3),
            config(2, "Draft two (unsaved edit)", true, 0.9, 0.9),
        ];
        let file = vec![config(1, "Saved by the editor", true, 0.5, 0.6)];
        merge_reloaded(&mut draft, &file, 1);
        assert_eq!(draft[0].widget.name, "Saved by the editor");
        assert!(!draft[0].widget.enabled, "the draft's switch stays");
        assert_eq!(draft[0].placement.x, 0.2);
        assert_eq!(draft[0].opacity, 0.3);
        assert_eq!(
            draft[1],
            config(2, "Draft two (unsaved edit)", true, 0.9, 0.9)
        );
    }

    #[test]
    fn reload_adds_a_widget_the_draft_does_not_have() {
        let mut draft = vec![config(1, "A", true, 0.2, 0.3)];
        let file = vec![
            config(1, "A", true, 0.2, 0.3),
            config(4, "New", true, 0.5, 0.6),
        ];
        merge_reloaded(&mut draft, &file, 4);
        assert_eq!(draft.len(), 2);
        assert_eq!(draft[1], file[1]);
    }

    #[test]
    fn reload_ignores_a_widget_the_file_does_not_have() {
        let mut draft = vec![config(1, "A", true, 0.2, 0.3)];
        let before = draft.clone();
        merge_reloaded(&mut draft, &[], 1);
        merge_reloaded(&mut draft, &[config(2, "B", true, 0.0, 0.5)], 7);
        assert_eq!(draft, before);
    }
}
