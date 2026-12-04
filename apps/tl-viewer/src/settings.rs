//! Settings window: edits the logger configuration (the same file the tray
//! logger reads) and tells a running logger to reload it.

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText};
use tl_capture::output::check_writable;
use tl_logger::Config;

/// Width of the label column, the same in every section.
const LABEL_WIDTH: f32 = 170.0;

pub struct SettingsWindow {
    open: bool,
    path: PathBuf,
    draft: Config,
    dir_text: String,
    message: Option<(bool, String)>,
}

/// What the window did this frame.
pub enum Outcome {
    None,
    /// Settings were saved; the recordings folder changed from `old` to `new`.
    Saved {
        old: PathBuf,
        new: PathBuf,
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
        }
    }

    /// Open the window with the settings currently on disk.
    pub fn open(&mut self) {
        self.message = None;
        match Config::load(&self.path) {
            Ok(c) => self.set_draft(c),
            Err(e) => {
                self.set_draft(Config::default());
                self.message = Some((true, format!("{e:#}\nShowing the defaults.")));
            }
        }
        self.open = true;
    }

    fn set_draft(&mut self, c: Config) {
        self.dir_text = c.output.dir.display().to_string();
        self.draft = c;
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
        outcome
    }

    fn contents(&mut self, ui: &mut egui::Ui, close: &mut bool) -> Outcome {
        let d = &mut self.draft;
        ui.heading("Recordings");
        egui::Grid::new("settings_output")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(LABEL_WIDTH)
            .show(ui, |ui| {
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
                ui.add(
                    egui::DragValue::new(&mut d.output.min_free_gb)
                        .range(0.0..=1000.0)
                        .speed(0.1)
                        .suffix(" GB free"),
                );
                ui.end_row();
            });

        ui.separator();
        ui.heading("Recording");
        egui::Grid::new("settings_capture")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(LABEL_WIDTH)
            .show(ui, |ui| {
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

        ui.separator();
        ui.heading("Games");
        egui::Grid::new("settings_games")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(LABEL_WIDTH)
            .show(ui, |ui| {
                for g in tl_games::GAMES {
                    ui.label("");
                    let section = d.games.entry(g.id.to_string()).or_default();
                    ui.checkbox(&mut section.enabled, format!("Record {}", g.name));
                    ui.end_row();
                    if let Some(rate) = g.record_rate {
                        ui.label(format!("{} {} rate", g.id.to_uppercase(), rate.page));
                        rate_value(ui, g.id, &rate, &mut section.record_rate_hz);
                        ui.end_row();
                    }
                }
            });
        ui.small(RATE_HELP);

        egui::CollapsingHeader::new("Advanced").show(ui, |ui| {
            egui::Grid::new("settings_advanced")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .min_col_width(LABEL_WIDTH)
                .show(ui, |ui| {
                    ui.label("Compression level");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut d.capture.zstd_level).range(1..=19))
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
                egui::Grid::new(("settings_polling", g.id))
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .min_col_width(LABEL_WIDTH)
                    .show(ui, |ui| {
                        ui.label("Polling period");
                        poll_value(ui, &mut section.poll_period_us, default.period);
                        ui.end_row();
                        ui.label("Sleep after a physics step");
                        poll_value(ui, &mut section.poll_after_frame_us, default.after_step);
                        ui.end_row();
                    });
            }
        });

        ui.separator();
        let mut outcome = Outcome::None;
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
                .on_hover_text("Fill in the default values (not saved yet)")
                .clicked()
            {
                let keep_dir = self.dir_text.clone();
                self.set_draft(Config::default());
                self.dir_text = keep_dir;
                self.message = None;
            }
        });
        if let Some((error, text)) = &self.message {
            let color = if *error {
                Color32::LIGHT_RED
            } else {
                Color32::LIGHT_GREEN
            };
            ui.colored_label(color, text);
        }
        ui.small(format!("Settings file: {}", self.path.display()));
        outcome
    }

    fn save(&mut self) -> Outcome {
        let dir = PathBuf::from(self.dir_text.trim());
        if dir.as_os_str().is_empty() {
            self.message = Some((true, "Choose a folder for the recordings.".into()));
            return Outcome::None;
        }
        if let Err(e) = check_writable(&dir) {
            self.message = Some((true, format!("Cannot write to {}: {e}", dir.display())));
            return Outcome::None;
        }
        if self.draft.output.file_name_template.trim().is_empty() {
            self.message = Some((true, "The file name must not be empty.".into()));
            return Outcome::None;
        }
        let old = Config::load(&self.path)
            .map(|c| c.output.dir)
            .unwrap_or_default();
        self.draft.output.dir = dir.clone();
        if let Err(e) = self.draft.save(&self.path) {
            self.message = Some((true, format!("{e:#}")));
            return Outcome::None;
        }
        let text = match tl_logger::notify_settings_changed() {
            Ok(true) => {
                "Saved. The logger applied them; a new folder is used from the next recording."
            }
            Ok(false) => "Saved. The logger is not running; it uses them when it starts.",
            Err(_) => "Saved. Restart the logger to apply them.",
        };
        self.message = Some((false, text.into()));
        Outcome::Saved { old, new: dir }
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
                .range(tl_logger::config::POLL_US_RANGE)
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
