//! Viewer for `.tlr` recordings: runs (split on restarts), channel plots
//! against time or stage distance with a shared cursor, run overlays (also
//! from several recordings of the same stage) and a track map. Run it after driving; it is not meant to run next to the game.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod files;
mod settings;
mod update;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Color32, Id, RichText};
use egui_plot::{Line, Plot, PlotBounds, PlotPoint, PlotPoints, PlotUi, Points};
use serde::{Deserialize, Serialize};
use tl_analysis::series::{decimate, nearest_index, time_delta, time_delta_over_time};
use tl_analysis::{Channel, Columns};
use tl_analysis::{Recording, Run};

use crate::files::FileEntry;
use crate::settings::{Outcome, SettingsWindow};

const RUN_COLORS: [Color32; 6] = [
    Color32::from_rgb(0x4e, 0xa1, 0xff),
    Color32::from_rgb(0xff, 0x8c, 0x1a),
    Color32::from_rgb(0x3c, 0xc8, 0x6e),
    Color32::from_rgb(0xe8, 0x4a, 0x5f),
    Color32::from_rgb(0xb0, 0x7c, 0xf0),
    Color32::from_rgb(0xd8, 0xc8, 0x3a),
];
/// Name colour of runs that did not reach the finish line.
const UNFINISHED: Color32 = Color32::from_rgb(0xf0, 0x5a, 0x5a);
/// Name colour of the fastest finished run of all open recordings.
const FASTEST: Color32 = Color32::from_rgb(0xc0, 0x6c, 0xff);
const PLOT_HEIGHT: f32 = 150.0;
const MAP_HEIGHT: f32 = 340.0;
const MAP_MAX_POINTS: usize = 4000;
/// The close-up map draws the whole run in more detail (~1 m between points on a 12 km stage).
const ZOOM_MAP_MAX_POINTS: usize = 20_000;
/// Smallest area around the car shown by the close-up map.
const ZOOM_MAP_MIN_HALF_M: f64 = 25.0;
/// Zoom per scrolled point with the left button held (a wheel notch is ~50 points, ~20 %).
const WHEEL_ZOOM_PER_POINT: f32 = 0.0036;
/// Resolution of the time delta plot.
const DELTA_STEP_M: f64 = 5.0;
const DELTA_STEP_S: f64 = 0.05;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Telemetry viewer")
            .with_inner_size([1400.0, 900.0]),
        ..Default::default()
    };
    // The first file is opened, the others are added for comparison.
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    eframe::run_native(
        "Telemetry viewer",
        options,
        Box::new(move |cc| Ok(Box::new(Viewer::new(cc, paths)))),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum XAxis {
    Time,
    Distance,
}

/// Settings remembered between sessions.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    folder: Option<PathBuf>,
    /// Ticked channels per game id (channel names differ between games).
    game_channels: HashMap<String, Vec<String>>,
    axis: XAxis,
    show_map: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: None,
            game_channels: HashMap::new(),
            axis: XAxis::Distance,
            show_map: true,
        }
    }
}

enum Msg {
    Opened(PathBuf, Box<Result<(Recording, Columns), String>>),
    Loaded(PathBuf, Result<Columns, String>),
}

struct Open {
    rec: Recording,
    /// Decoded physics channels by index into `rec.channels`.
    data: HashMap<usize, Vec<f32>>,
    /// Per channel: value range of every run, for a fixed y axis.
    ranges: HashMap<usize, Vec<(f32, f32)>>,
    pending: HashSet<usize>,
    /// Runs shown in the plots.
    shown: Vec<bool>,
}

/// A run ticked for display, with the recording it comes from.
struct Shown<'a> {
    open: &'a Open,
    run: &'a Run,
    color: Color32,
    name: String,
}

struct Viewer {
    settings: Settings,
    files: Vec<FileEntry>,
    /// Open recordings; the first one decides the stage, the others are
    /// recordings of the same stage added for comparison.
    opens: Vec<Open>,
    /// Recordings being opened: path and whether it is added to the open ones.
    loading: Vec<(PathBuf, bool)>,
    /// Recordings to add once the recording opened alone has loaded (it
    /// decides the stage, and would otherwise replace them).
    queued: Vec<PathBuf>,
    error: Option<String>,
    filter: String,
    /// Cursor position on the x axis (from the previous frame).
    hover_x: Option<f64>,
    /// Visible x range of the plots (from the previous frame).
    view_x: Option<(f64, f64)>,
    /// Reset the plots to the whole run on the next frame (new file or x axis).
    reset_view: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Channels of the open game (from the first open recording).
    catalog: Vec<Channel>,
    /// Game of the open recordings and its ticked channels (kept in
    /// `settings.game_channels` when another game is opened and on exit).
    game: Option<String>,
    channels: Vec<String>,
    /// What the game calls a run ("Run", "Lap").
    run_noun: &'static str,
    settings_window: SettingsWindow,
    updater: update::Updater,
}

impl Viewer {
    fn new(cc: &eframe::CreationContext<'_>, paths: Vec<PathBuf>) -> Self {
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        if settings.folder.is_none() {
            settings.folder = Some(files::logger_output_dir());
        }
        let (tx, rx) = channel();
        let mut v = Self {
            files: settings
                .folder
                .as_deref()
                .map(files::list)
                .unwrap_or_default(),
            settings,
            opens: Vec::new(),
            loading: Vec::new(),
            queued: Vec::new(),
            error: None,
            filter: String::new(),
            hover_x: None,
            view_x: None,
            reset_view: false,
            tx,
            rx,
            catalog: Vec::new(),
            game: None,
            channels: Vec::new(),
            run_noun: "Run",
            settings_window: SettingsWindow::new(),
            updater: update::Updater::start(&cc.egui_ctx),
        };
        for (i, p) in paths.into_iter().enumerate() {
            v.open_file(&cc.egui_ctx, p, i > 0);
        }
        v
    }

    /// Open `path` alone, or with `add` next to the open recordings (same stage only).
    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf, add: bool) {
        if add && self.opens.iter().any(|o| o.rec.path == path) {
            return;
        }
        // Decode the channels this game shows while opening (one pass).
        let preload = match tl_analysis::read_game(&path) {
            Ok(game) => self.channels_of(&game),
            Err(_) => Vec::new(), // opening reports the error
        };
        if !add {
            // A file opened alone supersedes everything pending.
            self.loading.clear();
            self.queued.clear();
        } else if self.loading.iter().any(|(_, a)| !a) {
            if !self.queued.contains(&path) {
                self.queued.push(path);
            }
            return;
        }
        self.loading.push((path.clone(), add));
        self.error = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = tl_games::open_recording(&path, &preload).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Opened(path, Box::new(res)));
            ctx.request_repaint();
        });
    }

    /// Ticked channels of `game` (its defaults the first time).
    fn channels_of(&self, game: &str) -> Vec<String> {
        if self.game.as_deref() == Some(game) {
            return self.channels.clone();
        }
        self.settings
            .game_channels
            .get(game)
            .cloned()
            .unwrap_or_else(|| {
                tl_games::get(game)
                    .map(|g| g.decoder.default_channels())
                    .unwrap_or_default()
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            })
    }

    /// The first open recording decides the game: switch the channel list.
    fn set_game(&mut self, rec: &Recording) {
        let game = rec.game().to_string();
        if self.game.as_deref() != Some(game.as_str()) {
            self.store_channels();
            self.channels = self.channels_of(&game);
            self.game = Some(game);
        }
        self.catalog = rec.channels.clone();
        self.run_noun = tl_games::get(rec.game()).map_or("Run", |g| g.decoder.run_noun());
    }

    /// Remember the ticked channels of the current game in the settings.
    fn store_channels(&mut self) {
        if let Some(g) = &self.game {
            self.settings
                .game_channels
                .insert(g.clone(), self.channels.clone());
        }
    }

    /// Start decoding selected channels that are not loaded yet.
    fn request_missing(&mut self, ctx: &egui::Context) {
        for i in 0..self.opens.len() {
            self.request_missing_in(ctx, i);
        }
    }

    fn request_missing_in(&mut self, ctx: &egui::Context, index: usize) {
        let open = &mut self.opens[index];
        let missing: Vec<usize> = self
            .channels
            .iter()
            .filter_map(|n| open.rec.channel_index(n))
            .filter(|i| !open.data.contains_key(i) && !open.pending.contains(i))
            .collect();
        if missing.is_empty() {
            return;
        }
        open.pending.extend(&missing);
        let chans: Vec<Channel> = missing
            .iter()
            .map(|&i| open.rec.channels[i].clone())
            .collect();
        let (src, path, tx, ctx) = (
            open.rec.source.clone(),
            open.rec.path.clone(),
            self.tx.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let res = src
                .load(&chans)
                .map(|cols| missing.into_iter().zip(cols).collect())
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Loaded(path, res));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Opened(path, res) => {
                    let Some(pos) = self.loading.iter().position(|(p, _)| *p == path) else {
                        continue; // superseded by another file
                    };
                    let (_, add) = self.loading.remove(pos);
                    if !add {
                        for p in std::mem::take(&mut self.queued) {
                            self.open_file(ctx, p, true);
                        }
                    }
                    match *res {
                        Ok((rec, cols)) => {
                            if add {
                                if let Err(e) = self.can_add(&rec) {
                                    self.error = Some(e);
                                    continue;
                                }
                            } else {
                                self.opens.clear();
                                self.set_game(&rec);
                            }
                            let shown = (0..rec.runs.len()).map(|_| true).collect();
                            let ranges = cols
                                .iter()
                                .map(|(i, v)| (*i, run_ranges(&rec.runs, v)))
                                .collect();
                            if !add {
                                self.reset_view = true;
                                self.view_x = None;
                            }
                            self.opens.push(Open {
                                rec,
                                ranges,
                                data: cols.into_iter().collect(),
                                pending: HashSet::new(),
                                shown,
                            });
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Msg::Loaded(path, res) => {
                    let Some(open) = self.opens.iter_mut().find(|o| o.rec.path == path) else {
                        continue;
                    };
                    match res {
                        Ok(cols) => {
                            for (i, v) in cols {
                                open.pending.remove(&i);
                                open.ranges.insert(i, run_ranges(&open.rec.runs, &v));
                                open.data.insert(i, v);
                            }
                        }
                        Err(e) => {
                            open.pending.clear();
                            self.error = Some(e);
                        }
                    }
                }
            }
        }
    }

    /// Stage of the open recordings (the first one decides).
    fn stage(&self) -> Option<String> {
        self.opens.first().and_then(|o| o.rec.stage())
    }

    /// Whether `rec` can be compared with the open recordings.
    fn can_add(&self, rec: &Recording) -> Result<(), String> {
        if self.opens.iter().any(|o| o.rec.path == rec.path) {
            return Err(format!("{} is already open", file_name(&rec.path)));
        }
        let Some(first) = self.opens.first() else {
            return Ok(());
        };
        match (first.rec.stage(), rec.stage()) {
            (Some(a), Some(b)) if a == b => Ok(()),
            (a, b) => Err(format!(
                "Only runs of the same stage can be compared: {} is {}, the open recording is {}",
                file_name(&rec.path),
                b.as_deref().unwrap_or("an unknown stage"),
                a.as_deref().unwrap_or("an unknown stage"),
            )),
        }
    }

    /// Runs ticked for display, from every open recording.
    fn shown_runs(&self) -> Vec<Shown<'_>> {
        let multi = self.opens.len() > 1;
        let mut out = Vec::new();
        let mut g = 0;
        for (fi, open) in self.opens.iter().enumerate() {
            for run in &open.rec.runs {
                let color = run_color(g);
                g += 1;
                if open.shown[run.index] && !run.frames.is_empty() {
                    out.push(Shown {
                        open,
                        run,
                        color,
                        name: run_name(self.run_noun, fi, run.index, multi),
                    });
                }
            }
        }
        out
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("Settings")
                .on_hover_text(
                    "Logger settings: recordings folder, file names, automatic recording",
                )
                .clicked()
            {
                self.settings_window.open();
            }
            if ui.button("Open file...").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("Telemetry recording", &["tlr"])
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_file()
            {
                self.open_file(ui.ctx(), p, false);
            }
            if ui
                .add_enabled(!self.opens.is_empty(), egui::Button::new("Compare file..."))
                .on_hover_text("Add runs from other recordings of the same stage")
                .clicked()
                && let Some(ps) = rfd::FileDialog::new()
                    .add_filter("Telemetry recording", &["tlr"])
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_files()
            {
                for p in ps {
                    self.open_file(ui.ctx(), p, true);
                }
            }
            ui.separator();
            ui.label("X axis:");
            let before = self.settings.axis;
            ui.radio_value(&mut self.settings.axis, XAxis::Distance, "Distance");
            ui.radio_value(&mut self.settings.axis, XAxis::Time, "Time");
            if self.settings.axis != before {
                self.reset_view = true;
                self.view_x = None;
                self.hover_x = None;
            }
            ui.separator();
            ui.checkbox(&mut self.settings.show_map, "Map");
            ui.separator();
            if let Some((p, _)) = self.loading.first() {
                ui.spinner();
                ui.label(format!("Loading {}", file_name(p)));
            } else if let [o] = self.opens.as_slice() {
                ui.label(RichText::new(format!("{}  |  {}", o.rec.car(), o.rec.track())).strong());
                ui.label(format!(
                    "{}  ({:.0} s)",
                    file_name(&o.rec.path),
                    o.rec.duration()
                ));
            } else if let Some(o) = self.opens.first() {
                ui.label(RichText::new(o.rec.track()).strong());
                ui.label(format!("{} recordings", self.opens.len()));
            }
            if self.opens.iter().any(|o| o.rec.damaged_tail.is_some()) {
                ui.colored_label(Color32::ORANGE, "a file was not closed cleanly");
            }
            if self.opens.iter().any(|o| !o.pending.is_empty()) {
                ui.spinner();
            }
            if let Some(e) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.version_button(ui);
            });
        });
    }

    /// Current version; "Update to <version>" when a newer release exists.
    fn version_button(&mut self, ui: &mut egui::Ui) {
        let current = format!("v{}", update::CURRENT);
        match self.updater.state() {
            update::State::Checking => {
                ui.add_enabled(false, egui::Button::new(current))
                    .on_disabled_hover_text("Checking for updates...");
            }
            update::State::UpToDate => {
                if ui
                    .button(current)
                    .on_hover_text("This is the latest version. Click to check again.")
                    .clicked()
                {
                    self.updater.check(ui.ctx());
                }
            }
            update::State::Failed(e) => {
                if ui
                    .button(RichText::new(current).color(Color32::ORANGE))
                    .on_hover_text(format!(
                        "{e}
Click to check again."
                    ))
                    .clicked()
                {
                    self.updater.check(ui.ctx());
                }
            }
            update::State::Available(r) => {
                let text = RichText::new(format!("Update to {}", r.version))
                    .color(Color32::BLACK)
                    .strong();
                if ui
                    .add(egui::Button::new(text).fill(Color32::from_rgb(0x3c, 0xc8, 0x6e)))
                    .on_hover_text(format!(
                        "Download {} and install it (the viewer and the logger are closed                          and started again; settings and recordings are kept).
{}",
                        r.asset, r.url
                    ))
                    .clicked()
                {
                    self.updater.install(ui.ctx(), r);
                }
            }
            update::State::Downloading(r) => {
                ui.add_enabled(
                    false,
                    egui::Button::new(format!("Downloading {}...", r.version)),
                );
                ui.spinner();
            }
            update::State::Installing => {
                ui.add_enabled(false, egui::Button::new("Installing..."));
            }
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Recordings");
        ui.horizontal(|ui| {
            if ui.button("Folder...").clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_folder()
            {
                self.files = files::list(&dir);
                self.settings.folder = Some(dir);
            }
            if ui.button("Refresh").clicked()
                && let Some(dir) = &self.settings.folder
            {
                self.files = files::list(dir);
            }
        });
        if let Some(dir) = &self.settings.folder {
            ui.small(dir.display().to_string());
        }
        let mut clicked = None;
        let stage = self.stage();
        egui::ScrollArea::vertical()
            .id_salt("files")
            .max_height(220.0)
            .show(ui, |ui| {
                if self.files.is_empty() {
                    ui.weak("No .tlr files in this folder");
                }
                for f in &self.files {
                    let current = self.opens.iter().any(|o| o.rec.path == f.path);
                    let same_stage = stage.is_some() && f.stage == stage;
                    ui.horizontal(|ui| {
                        // "+" adds the file to the comparison; only for the same stage.
                        let add = ui
                            .add_enabled(same_stage && !current, egui::Button::new("+").small())
                            .on_hover_text("Compare: add the runs of this recording")
                            .on_disabled_hover_text(if current {
                                "Already open"
                            } else if stage.is_none() {
                                "Open a recording first"
                            } else {
                                "Different stage: only runs of the same stage can be compared"
                            });
                        if add.clicked() {
                            clicked = Some((f.path.clone(), true));
                        }
                        let text = if stage.is_some() && !same_stage {
                            RichText::new(&f.label).weak()
                        } else {
                            RichText::new(&f.label)
                        };
                        let hover = format!(
                            "{}\n{}",
                            f.stage.as_deref().unwrap_or("unknown stage"),
                            f.path.display()
                        );
                        if ui
                            .selectable_label(current, text)
                            .on_hover_text(hover)
                            .clicked()
                        {
                            clicked = Some((f.path.clone(), false));
                        }
                    });
                }
            });
        if let Some((p, add)) = clicked {
            self.open_file(ui.ctx(), p, add);
        }

        ui.separator();
        let noun = self.run_noun;
        ui.heading(format!("{noun}s"));
        if self.opens.is_empty() {
            ui.weak("Open a recording");
        }
        let multi = self.opens.len() > 1;
        let fastest = fastest_run(&self.opens);
        let mut remove = None;
        let mut g = 0;
        for (fi, o) in self.opens.iter_mut().enumerate() {
            if multi {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("x")
                        .on_hover_text("Remove from the comparison")
                        .clicked()
                    {
                        remove = Some(fi);
                    }
                    ui.label(RichText::new(format!("{}", file_letter(fi))).strong())
                        .on_hover_text(o.rec.path.display().to_string());
                    ui.label(format!("{}  {}", o.rec.car(), file_name(&o.rec.path)));
                });
            }
            for (i, run) in o.rec.runs.iter().enumerate() {
                let color = run_color(g);
                g += 1;
                ui.horizontal(|ui| {
                    if multi {
                        ui.add_space(12.0);
                    }
                    ui.checkbox(&mut o.shown[i], "");
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color);
                    let text = RichText::new(run_label(&run_name(noun, fi, i, multi), run));
                    if fastest == Some((fi, i)) {
                        ui.label(text.color(FASTEST).strong())
                            .on_hover_text("Fastest complete run of all open recordings");
                    } else if run.finished {
                        ui.label(text)
                            .on_hover_text("Complete: from the start line to the finish line");
                    } else {
                        ui.label(text.color(UNFINISHED)).on_hover_text(
                            "Incomplete: restart, exit, out lap or the recording started late",
                        );
                    }
                });
            }
        }
        if let Some(fi) = remove {
            self.opens.remove(fi);
            self.reset_view = true;
            self.view_x = None;
        }
        if multi {
            ui.small(
                "Δt is measured against the fastest ticked finished run (or the first ticked run).",
            );
        } else if !self.opens.is_empty() {
            ui.small(
                "Use + next to a recording of the same stage to compare runs from several files.",
            );
        }

        ui.separator();
        ui.heading("Channels");
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("filter"));
        let filter = self.filter.to_lowercase();
        egui::ScrollArea::vertical()
            .id_salt("channels")
            .show(ui, |ui| {
                let mut i = 0;
                while i < self.catalog.len() {
                    let field = self.catalog[i].group;
                    let end = i + self.catalog[i..]
                        .iter()
                        .take_while(|c| c.group == field)
                        .count();
                    let group: Vec<usize> = (i..end)
                        .filter(|&k| filter.is_empty() || self.catalog[k].name.contains(&filter))
                        .collect();
                    if group.len() == 1 && end - i == 1 {
                        channel_checkbox(ui, &mut self.channels, &self.catalog[i]);
                    } else if !group.is_empty() {
                        egui::CollapsingHeader::new(field)
                            .id_salt(field)
                            .default_open(!filter.is_empty())
                            .show(ui, |ui| {
                                for k in group {
                                    channel_checkbox(ui, &mut self.channels, &self.catalog[k]);
                                }
                            });
                    }
                    i = end;
                }
            });
    }

    /// Map and values at the cursor; a fixed panel so the plots never move.
    fn info_panel(&mut self, ui: &mut egui::Ui) {
        let axis = self.settings.axis;
        let runs = self.shown_runs();
        let (hover_x, view_x) = (self.hover_x, self.view_x);
        egui::ScrollArea::vertical().id_salt("info").show(ui, |ui| {
            if self.settings.show_map {
                map_plot(ui, &runs, axis, hover_x);
                ui.add_space(4.0);
                zoom_map_plot(ui, &runs, axis, hover_x, view_x);
                ui.separator();
            }
            values_or_help(ui, &runs, axis, hover_x, &self.channels, &self.catalog);
        });
    }
}

fn values_or_help(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    hover_x: Option<f64>,
    channels: &[String],
    catalog: &[Channel],
) {
    match hover_x {
        Some(x) => cursor_values(ui, runs, axis, x, channels, catalog),
        None => {
            ui.weak("Hover a plot to see values here.");
            ui.weak(
                "Drag to pan; hold the left button and scroll up/down (or Ctrl + wheel) to zoom; double click to reset.",
            );
        }
    }
}

impl Viewer {
    fn central(&mut self, ui: &mut egui::Ui) {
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
                    let resp = Plot::new("delta")
                        .height(PLOT_HEIGHT)
                        .link_axis(link, [true, false])
                        .link_cursor(link, [true, false])
                        .allow_scroll(false)
                        .y_axis_label(format!("Δt vs {} [s]", reference.name))
                        .y_axis_min_width(60.0)
                        .allow_zoom([true, false])
                        .allow_drag([true, false])
                        .reset_if(reset)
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
                            set_y_range(pu, range);
                            if pu.auto_bounds().x
                                && let Some(full) = full_x
                            {
                                pu.set_plot_bounds_x(full.0..=full.1);
                            }
                            lmb_wheel_zoom(pu);
                            pu.pointer_coordinate().map(|p| p.x)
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
                    if runs.iter().any(|s| !s.open.data.contains_key(&ci)) {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("decoding {name}..."));
                        });
                        continue;
                    }
                    let label = if ch.unit.is_empty() {
                        ch.name.clone()
                    } else {
                        format!("{} [{}]", ch.name, ch.unit)
                    };
                    // Whole-run value range of the shown runs: zooming and
                    // panning never change the y axis.
                    let range = runs
                        .iter()
                        .filter_map(|s| s.open.ranges.get(&ci).map(|r| r[s.run.index]))
                        .filter(|(a, b)| a <= b)
                        .reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)));
                    let resp = Plot::new(("channel", ci))
                        .height(PLOT_HEIGHT)
                        .link_axis(link, [true, false])
                        .link_cursor(link, [true, false])
                        .allow_scroll(false)
                        .allow_zoom([true, false])
                        .allow_drag([true, false])
                        .y_axis_label(label)
                        .y_axis_min_width(60.0)
                        .reset_if(reset)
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
                            set_y_range(pu, range);
                            if pu.auto_bounds().x
                                && let Some(full) = full_x
                            {
                                pu.set_plot_bounds_x(full.0..=full.1);
                            }
                            lmb_wheel_zoom(pu);
                            pu.pointer_coordinate().map(|p| p.x)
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

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive(ui.ctx());
        self.request_missing(ui.ctx());
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("side")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| self.side_panel(ui));
        if !self.opens.is_empty() {
            egui::Panel::right("info")
                .resizable(true)
                .default_size(380.0)
                .show(ui, |ui| self.info_panel(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.central(ui));

        if let Outcome::Saved { old, new } = self.settings_window.show(ui.ctx()) {
            // Follow the logger to its new folder unless another one was chosen here.
            if self.settings.folder.is_none() || self.settings.folder.as_ref() == Some(&old) {
                self.files = files::list(&new);
                self.settings.folder = Some(new);
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.store_channels();
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }
}

fn channel_checkbox(ui: &mut egui::Ui, selected: &mut Vec<String>, ch: &Channel) {
    let mut on = selected.contains(&ch.name);
    let text = if ch.unit.is_empty() {
        ch.name.clone()
    } else {
        format!("{} [{}]", ch.name, ch.unit)
    };
    if ui.checkbox(&mut on, text).changed() {
        if on {
            selected.push(ch.name.clone());
        } else {
            selected.retain(|n| n != &ch.name);
        }
    }
}

fn x_axis(run: &Run, axis: XAxis) -> &[f64] {
    match axis {
        XAxis::Time => &run.x_time,
        XAxis::Distance => &run.x_dist,
    }
}

fn run_color(i: usize) -> Color32 {
    RUN_COLORS[i % RUN_COLORS.len()]
}

/// Recording and run index of the fastest finished run of all open recordings.
fn fastest_run(opens: &[Open]) -> Option<(usize, usize)> {
    opens
        .iter()
        .enumerate()
        .flat_map(|(fi, o)| {
            o.rec
                .runs
                .iter()
                .enumerate()
                .filter(|(_, r)| r.finished)
                .map(move |(i, r)| ((fi, i), r.stage_time))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// Index (in `runs`) of the run the time delta is measured against: the
/// fastest finished run if any is shown, else the first shown run.
fn delta_reference(runs: &[Shown<'_>]) -> Option<usize> {
    runs.iter()
        .enumerate()
        .filter(|(_, s)| s.run.finished)
        .min_by(|a, b| a.1.run.stage_time.total_cmp(&b.1.run.stage_time))
        .map(|(i, _)| i)
        .or((!runs.is_empty()).then_some(0))
}

fn run_label(name: &str, run: &Run) -> String {
    match run.clock_zero {
        Some(_) => format!(
            "{name}: {}  {:.2} km",
            format_clock(run.stage_time),
            run.length / 1000.0
        ),
        None => format!("{name}: not started"),
    }
}

/// "Run 2" with one recording open, "B2" (recording B, run 2) when comparing.
fn run_name(noun: &str, file: usize, run: usize, multi: bool) -> String {
    if multi {
        format!("{}{}", file_letter(file), run + 1)
    } else {
        format!("{noun} {}", run + 1)
    }
}

fn file_letter(i: usize) -> char {
    char::from(b'A' + (i % 26) as u8)
}

fn format_clock(s: f32) -> String {
    let m = (s / 60.0).floor();
    format!("{}:{:06.3}", m as u32, s - m * 60.0)
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Physics frame of `run` at the cursor.
fn frame_at(run: &Run, axis: XAxis, x: f64) -> Option<usize> {
    nearest_index(x_axis(run, axis), x).map(|i| run.frames.start + i)
}

/// Plot position of a map position `[east, north]` (north up).
fn map_point(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

/// Track seen from above, one line per run, with the cursor position.
fn map_plot(ui: &mut egui::Ui, runs: &[Shown<'_>], axis: XAxis, x: Option<f64>) {
    Plot::new("map")
        .height(MAP_HEIGHT)
        .data_aspect(1.0)
        .show_axes([false, false])
        .allow_scroll(false)
        .show(ui, |pu| {
            for s in runs {
                let gfx = &s.open.rec.positions[s.run.pos.clone()];
                let step = gfx.len().div_ceil(MAP_MAX_POINTS).max(1);
                let pts: Vec<[f64; 2]> = gfx.iter().step_by(step).map(|&p| map_point(p)).collect();
                pu.line(Line::new(s.name.as_str(), PlotPoints::new(pts)).color(s.color));
                if let Some(p) = x.and_then(|x| car_position(s, axis, x)) {
                    pu.points(Points::new("", vec![p]).radius(5.0).color(s.color));
                }
            }
        });
}

/// Map position of `run`'s car at plot x `x`.
fn car_position(s: &Shown<'_>, axis: XAxis, x: f64) -> Option<[f64; 2]> {
    let (rec, run) = (&s.open.rec, s.run);
    let fi = frame_at(run, axis, x)?;
    let gi = nearest_index(&rec.pos_t, rec.frame_t[fi])?;
    Some(map_point(rec.positions[gi]))
}

/// Stage distance (m) covered by the plot x range `lo..hi` of `run`.
fn view_width_m(run: &Run, axis: XAxis, lo: f64, hi: f64) -> Option<f64> {
    match axis {
        XAxis::Distance => Some(hi - lo),
        XAxis::Time => {
            let a = nearest_index(&run.x_time, lo)?;
            let b = nearest_index(&run.x_time, hi)?;
            Some(run.x_dist[b] - run.x_dist[a])
        }
    }
}

/// Close-up map that follows the plots: it shows as much road as the plots
/// show (the visible distance), always centred on the car of the run the
/// time delta is measured against (see [`delta_reference`]) at the cursor
/// (or at the middle of the visible range).
fn zoom_map_plot(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    hover_x: Option<f64>,
    view_x: Option<(f64, f64)>,
) {
    let Some(reference) = delta_reference(runs).map(|i| &runs[i]) else {
        return;
    };
    let xs = x_axis(reference.run, axis);
    let (lo, hi) = view_x.unwrap_or((
        xs.first().copied().unwrap_or(0.0),
        xs.last().copied().unwrap_or(0.0),
    ));
    let x = hover_x.unwrap_or((lo + hi) / 2.0);
    let center = car_position(reference, axis, x);
    let half = view_width_m(reference.run, axis, lo, hi)
        .unwrap_or(1000.0)
        .max(2.0 * ZOOM_MAP_MIN_HALF_M)
        / 2.0;

    Plot::new("map_zoom")
        .height(MAP_HEIGHT)
        .data_aspect(1.0)
        .show_axes([false, false])
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .show(ui, |pu| {
            if let Some(c) = center {
                pu.set_plot_bounds(PlotBounds::from_min_max(
                    [c[0] - half, c[1] - half],
                    [c[0] + half, c[1] + half],
                ));
            }
            for s in runs {
                let gfx = &s.open.rec.positions[s.run.pos.clone()];
                let step = gfx.len().div_ceil(ZOOM_MAP_MAX_POINTS).max(1);
                let pts: Vec<[f64; 2]> = gfx.iter().step_by(step).map(|&p| map_point(p)).collect();
                pu.line(
                    Line::new(s.name.as_str(), PlotPoints::new(pts))
                        .color(s.color)
                        .width(2.0),
                );
                if let Some(p) = car_position(s, axis, x) {
                    pu.points(Points::new("", vec![p]).radius(6.0).color(s.color));
                }
            }
        });
}

/// Values of the selected channels at the cursor, one column per run.
fn cursor_values(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    x: f64,
    names: &[String],
    catalog: &[Channel],
) {
    let unit = match axis {
        XAxis::Time => "s",
        XAxis::Distance => "m",
    };
    egui::Grid::new("cursor").striped(true).show(ui, |ui| {
        ui.label(format!("at {x:.1} {unit}"));
        for s in runs {
            ui.colored_label(s.color, &s.name);
        }
        ui.end_row();
        for name in names {
            let Some(ci) = catalog.iter().position(|c| &c.name == name) else {
                continue;
            };
            ui.label(name);
            for s in runs {
                match (s.open.data.get(&ci), frame_at(s.run, axis, x)) {
                    (Some(values), Some(fi)) => ui.monospace(format!("{:>9.2}", values[fi])),
                    _ => ui.label("-"),
                };
            }
            ui.end_row();
        }
    });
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
fn run_ranges(runs: &[Run], values: &[f32]) -> Vec<(f32, f32)> {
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

/// `Plot::reset` when `on`.
trait ResetIf {
    fn reset_if(self, on: bool) -> Self;
}

impl ResetIf for Plot<'_> {
    fn reset_if(self, on: bool) -> Self {
        if on { self.reset() } else { self }
    }
}
