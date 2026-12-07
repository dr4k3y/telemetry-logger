//! Settings window: edits the logger configuration (the same file the tray
//! logger and the overlay read) and tells them to reload it. Two tabs:
//! General (recording) and Overlays (in-game overlays).

use std::path::PathBuf;
use std::process::Command;

use eframe::egui::{self, RichText};
use tl_capture::output::check_writable;
use tl_settings::Config;
use tl_settings::config::ZSTD_LEVEL_RANGE;
use tl_settings::overlay_exe;
use tl_win::ui::NamedEvent;

use crate::overlays_tab::{self, Action, OverlaysTab};
use crate::theme::{self, icons};
use crate::trim::{self, Trimmer};
use crate::ui_common::{
    self, ButtonSize, Message, confirm_inline, icon_text_button, row, section, segmented,
};

/// Width of the label column, the same in every section.
pub(crate) const LABEL_WIDTH: f32 = 170.0;

/// Kept for the Overlays tab files until they call `ui_common::form_grid`.
#[allow(dead_code, reason = "the Overlays tab moves to ui_common::form_grid")]
pub(crate) fn form_grid(id: impl egui::AsIdSalt) -> egui::Grid {
    ui_common::form_grid(id, LABEL_WIDTH)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Overlays,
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
        Some((widget, self.draft.overlays.next_free_widget_id(&self.path)))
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
            Ok(c) => self.draft.overlays.merge_reloaded(&c.overlays, id),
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
        self.tab_bar(ui);
        ui.separator();
        let mut outcome = match self.tab {
            Tab::General => {
                self.general(ui);
                Outcome::None
            }
            Tab::Overlays => self.overlays_page(ui),
        };
        ui.separator();
        if let Some(saved) = self.button_row(ui, close) {
            outcome = saved;
        }
        if let Some(message) = &self.message {
            message.show(ui);
        }
        ui.label(
            RichText::new(format!("Settings file: {}", self.path.display()))
                .small()
                .color(theme::TEXT_MUTED),
        );
        outcome
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        segmented(ui, &mut self.tab, |s| {
            s.option(Tab::General, "General");
            s.option(Tab::Overlays, "Overlays");
        });
    }

    /// The Overlays tab and the action it asked for.
    fn overlays_page(&mut self, ui: &mut egui::Ui) -> Outcome {
        let mut outcome = Outcome::None;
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
        outcome
    }

    /// Save, Close and Defaults. Returns the outcome when Save was pressed.
    fn button_row(&mut self, ui: &mut egui::Ui, close: &mut bool) -> Option<Outcome> {
        ui.horizontal(|ui| {
            let mut outcome = None;
            // The window stays open after saving so the confirmation is visible.
            if ui
                .add(icon_text_button(icons::SAVE, "Save").primary())
                .clicked()
            {
                outcome = Some(self.save());
            }
            if ui.button("Close").clicked() {
                *close = true;
            }
            if ui
                .button("Defaults")
                .on_hover_text("Fill in the default values of this tab (not saved yet)")
                .clicked()
            {
                self.reset_tab();
            }
            outcome
        })
        .inner
    }

    /// Fill in the default values of the current tab (not saved yet).
    fn reset_tab(&mut self) {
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

    /// Folder with the recordings (as typed, or the saved one).
    fn recordings_dir(&self) -> PathBuf {
        crate::files::typed_or_saved_dir(&self.dir_text, &self.draft.output.dir)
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
        self.capture_section(ui);
        self.games_section(ui);
        self.advanced_section(ui);
    }

    /// Folder, file name and low disk warning.
    fn output_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "Recordings");
        self.output_grid(ui);
        if self.confirm_trim {
            self.trim_confirmation(ui);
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

    /// The folder, file name and low disk rows, with the Trim button.
    fn output_grid(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        ui_common::form_grid("settings_output", LABEL_WIDTH).show(ui, |ui| {
            row(ui, "Folder", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(300.0));
                    if ui
                        .add(icon_text_button(icons::FOLDER, "Browse..."))
                        .clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Folder for telemetry recordings")
                            .set_directory(&self.dir_text)
                            .pick_folder()
                    {
                        self.dir_text = dir.display().to_string();
                    }
                });
            });
            row(ui, "", |ui| {
                ui.checkbox(
                    &mut d.output.per_game_subfolders,
                    "Separate subfolder per game (ACR, LMU, ...)",
                )
                .on_hover_text(
                    "The viewer and Trim recordings look for recordings only in these subfolders.",
                );
            });
            row(ui, "File name", |ui| {
                ui.vertical(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut d.output.file_name_template)
                            .desired_width(300.0),
                    );
                    ui.small("{date} {time} {game} {car} {track}");
                });
            });
            row(ui, "Low disk warning", |ui| {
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
                        .on_hover_text(trim_help())
                        .clicked()
                    {
                        self.confirm_trim = true;
                        self.message = None;
                    }
                });
            });
        });
    }

    /// The warning and the Trim and Cancel buttons.
    fn trim_confirmation(&mut self, ui: &mut egui::Ui) {
        let dir = self.recordings_dir();
        let warning = RichText::new(format!(
                "Removes unfinished ACR runs from every recording in {}the {} subfolders of {}, and deletes recordings without a finished run or complete lap. This cannot be undone.",
                if self.draft.output.per_game_subfolders { "" } else { "that folder and " },
                game_folder_names(),
                dir.display()
            ))
        .color(theme::WARN);
        match confirm_inline(ui, warning, "Trim", "Cancel", ButtonSize::Normal) {
            Some(true) => {
                self.confirm_trim = false;
                let level = self.draft.capture.zstd_level;
                self.trimmer = Some(Trimmer::start(
                    ui.ctx(),
                    &dir,
                    !self.draft.output.per_game_subfolders,
                    level,
                ));
            }
            Some(false) => self.confirm_trim = false,
            None => {}
        }
    }

    /// Automatic recording and the stop timers.
    fn capture_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        section(ui, "Recording");
        ui_common::form_grid("settings_capture", LABEL_WIDTH).show(ui, |ui| {
            row(ui, "", |ui| {
                ui.checkbox(
                    &mut d.capture.auto_record,
                    "Record automatically while driving",
                )
            });
            row(ui, "Stop in menu after", |ui| {
                ui.add(
                    egui::DragValue::new(&mut d.capture.menu_grace_s)
                        .range(1..=600)
                        .suffix(" s"),
                )
            });
            row(ui, "Stop when paused after", |ui| {
                ui.add(
                    egui::DragValue::new(&mut d.capture.idle_timeout_s)
                        .range(5..=3600)
                        .suffix(" s"),
                )
            });
        });
    }

    /// Which games are recorded, and their recording rate.
    fn games_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        section(ui, "Games");
        ui_common::form_grid("settings_games", LABEL_WIDTH).show(ui, |ui| {
            for g in tl_games::GAMES {
                let section = d.games.entry(g.id.to_string()).or_default();
                row(ui, "", |ui| {
                    ui.checkbox(&mut section.enabled, format!("Record {}", g.name))
                });
                if g.decoder.trims_runs() {
                    row(ui, "", |ui| {
                        ui.checkbox(
                            &mut section.discard_unfinished_runs,
                            "Keep only finished runs",
                        )
                        .on_hover_text(DISCARD_HELP)
                    });
                }
                if let Some(rate) = g.record_rate {
                    let label = format!("{} {} rate", g.id.to_uppercase(), rate.page);
                    row(ui, &label, |ui| {
                        rate_value(ui, g.id, &rate, &mut section.record_rate_hz)
                    });
                }
            }
        });
        ui.small(RATE_HELP);
    }

    /// Compression level and the per-game polling, under a collapsed header.
    fn advanced_section(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.draft;
        ui_common::collapsing("Advanced").show(ui, |ui| {
            ui_common::form_grid("settings_advanced", LABEL_WIDTH).show(ui, |ui| {
                row(ui, "Compression level", |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut d.capture.zstd_level).range(ZSTD_LEVEL_RANGE),
                        )
                        .on_hover_text(COMPRESSION_HELP);
                        ui.label(compression_hint(d.capture.zstd_level));
                    });
                });
            });
            ui.small(COMPRESSION_HELP);

            // Polling is tuned per game; unchanged values follow the game's defaults.
            for g in tl_games::GAMES {
                let Some(default) = g.polling else { continue };
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{} polling", g.name)).strong());
                ui.small("Trades CPU use against missed physics steps; see the docs folder.");
                let section = d.games.entry(g.id.to_string()).or_default();
                ui_common::form_grid(("settings_polling", g.id), LABEL_WIDTH).show(ui, |ui| {
                    row(ui, "Polling period", |ui| {
                        poll_value(ui, &mut section.poll_period_us, default.period)
                    });
                    row(ui, "Sleep after a physics step", |ui| {
                        poll_value(ui, &mut section.poll_after_frame_us, default.after_step)
                    });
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

/// Hover text of the trim button, naming the game subfolders.
fn trim_help() -> String {
    format!(
        "Remove unfinished runs from every recording in the game subfolders ({}) of the folder and delete recordings without a finished run or complete lap.",
        game_folder_names()
    )
}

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
