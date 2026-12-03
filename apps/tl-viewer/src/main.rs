//! Viewer for `.tlr` recordings: runs (split on restarts), channel plots
//! against time or stage distance with a shared cursor, run overlays and a
//! track map. Run it after driving; it is not meant to run next to the game.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod files;
mod settings;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Color32, Id, RichText};
use egui_plot::{Line, Plot, PlotBounds, PlotPoint, PlotPoints, PlotUi, Points};
use serde::{Deserialize, Serialize};
use tl_acr::{Channel, Page, page_channels};
use tl_analysis::series::{decimate, nearest_index, time_delta, time_delta_over_time};
use tl_analysis::{Recording, Run};

use crate::files::FileEntry;
use crate::settings::{Outcome, SettingsWindow};

const DEFAULT_CHANNELS: &[&str] = &["speed_kmh", "rpms", "gear", "gas", "brake", "steer_angle"];
const RUN_COLORS: [Color32; 6] = [
    Color32::from_rgb(0x4e, 0xa1, 0xff),
    Color32::from_rgb(0xff, 0x8c, 0x1a),
    Color32::from_rgb(0x3c, 0xc8, 0x6e),
    Color32::from_rgb(0xe8, 0x4a, 0x5f),
    Color32::from_rgb(0xb0, 0x7c, 0xf0),
    Color32::from_rgb(0xd8, 0xc8, 0x3a),
];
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
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    eframe::run_native(
        "Telemetry viewer",
        options,
        Box::new(move |cc| Ok(Box::new(Viewer::new(cc, path)))),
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
    channels: Vec<String>,
    axis: XAxis,
    show_map: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: None,
            channels: DEFAULT_CHANNELS.iter().map(|s| s.to_string()).collect(),
            axis: XAxis::Distance,
            show_map: true,
        }
    }
}

type Columns = Vec<(usize, Vec<f32>)>;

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

struct Viewer {
    settings: Settings,
    files: Vec<FileEntry>,
    open: Option<Open>,
    loading: Option<PathBuf>,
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
    /// Physics channel catalog (same for every ACR recording).
    catalog: Vec<Channel>,
    settings_window: SettingsWindow,
}

impl Viewer {
    fn new(cc: &eframe::CreationContext<'_>, path: Option<PathBuf>) -> Self {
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
            open: None,
            loading: None,
            error: None,
            filter: String::new(),
            hover_x: None,
            view_x: None,
            reset_view: false,
            tx,
            rx,
            catalog: page_channels(Page::Physics),
            settings_window: SettingsWindow::new(),
        };
        if let Some(p) = path {
            v.open_file(&cc.egui_ctx, p);
        }
        v
    }

    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        let wanted: Vec<usize> = self
            .settings
            .channels
            .iter()
            .filter_map(|n| self.catalog.iter().position(|c| &c.name == n))
            .collect();
        let preload: Vec<Channel> = wanted.iter().map(|&i| self.catalog[i].clone()).collect();
        self.loading = Some(path.clone());
        self.error = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = Recording::open(&path, &preload)
                .map(|(rec, cols)| (rec, wanted.into_iter().zip(cols).collect()))
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Opened(path, Box::new(res)));
            ctx.request_repaint();
        });
    }

    /// Start decoding selected channels that are not loaded yet.
    fn request_missing(&mut self, ctx: &egui::Context) {
        let Some(open) = &mut self.open else { return };
        let missing: Vec<usize> = self
            .settings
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
            open.rec.physics.clone(),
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

    fn receive(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Opened(path, res) => {
                    if self.loading.as_ref() != Some(&path) {
                        continue; // superseded by another file
                    }
                    self.loading = None;
                    match *res {
                        Ok((rec, cols)) => {
                            let shown = (0..rec.runs.len()).map(|_| true).collect();
                            let ranges = cols
                                .iter()
                                .map(|(i, v)| (*i, run_ranges(&rec.runs, v)))
                                .collect();
                            self.reset_view = true;
                            self.view_x = None;
                            self.open = Some(Open {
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
                    let Some(open) = self.open.as_mut().filter(|o| o.rec.path == path) else {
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
                self.open_file(ui.ctx(), p);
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
            if let Some(p) = &self.loading {
                ui.spinner();
                ui.label(format!("Loading {}", file_name(p)));
            } else if let Some(o) = &self.open {
                ui.label(RichText::new(format!("{}  |  {}", o.rec.car(), o.rec.track())).strong());
                ui.label(format!(
                    "{}  ({:.0} s)",
                    file_name(&o.rec.path),
                    o.rec.duration()
                ));
                if o.rec.damaged_tail.is_some() {
                    ui.colored_label(Color32::ORANGE, "file was not closed cleanly");
                }
                if !o.pending.is_empty() {
                    ui.spinner();
                }
            }
            if let Some(e) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
        });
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
        egui::ScrollArea::vertical()
            .id_salt("files")
            .max_height(220.0)
            .show(ui, |ui| {
                if self.files.is_empty() {
                    ui.weak("No .tlr files in this folder");
                }
                for f in &self.files {
                    let current = self.open.as_ref().is_some_and(|o| o.rec.path == f.path);
                    if ui
                        .selectable_label(current, &f.label)
                        .on_hover_text(f.path.display().to_string())
                        .clicked()
                    {
                        clicked = Some(f.path.clone());
                    }
                }
            });
        if let Some(p) = clicked {
            self.open_file(ui.ctx(), p);
        }

        ui.separator();
        ui.heading("Runs");
        if let Some(o) = &mut self.open {
            for (i, run) in o.rec.runs.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut o.shown[i], "");
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 2.0, run_color(i));
                    ui.label(run_label(run));
                });
            }
        } else {
            ui.weak("Open a recording");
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
                    let field = self.catalog[i].field;
                    let end = i + self.catalog[i..]
                        .iter()
                        .take_while(|c| c.field == field)
                        .count();
                    let group: Vec<usize> = (i..end)
                        .filter(|&k| filter.is_empty() || self.catalog[k].name.contains(&filter))
                        .collect();
                    if group.len() == 1 && end - i == 1 {
                        channel_checkbox(ui, &mut self.settings.channels, &self.catalog[i]);
                    } else if !group.is_empty() {
                        egui::CollapsingHeader::new(field)
                            .id_salt(field)
                            .default_open(!filter.is_empty())
                            .show(ui, |ui| {
                                for k in group {
                                    channel_checkbox(
                                        ui,
                                        &mut self.settings.channels,
                                        &self.catalog[k],
                                    );
                                }
                            });
                    }
                    i = end;
                }
            });
    }

    /// Map and values at the cursor; a fixed panel so the plots never move.
    fn info_panel(&mut self, ui: &mut egui::Ui) {
        let Some(o) = &self.open else { return };
        let axis = self.settings.axis;
        let runs: Vec<&Run> = o
            .rec
            .runs
            .iter()
            .filter(|r| o.shown[r.index] && !r.phys.is_empty())
            .collect();
        let (hover_x, view_x) = (self.hover_x, self.view_x);
        egui::ScrollArea::vertical().id_salt("info").show(ui, |ui| {
            if self.settings.show_map {
                map_plot(ui, &o.rec, &runs, axis, hover_x);
                ui.add_space(4.0);
                zoom_map_plot(ui, &o.rec, &runs, axis, hover_x, view_x);
                ui.separator();
            }
            values_or_help(ui, o, &runs, axis, hover_x, &self.settings.channels);
        });
    }
}

fn values_or_help(
    ui: &mut egui::Ui,
    o: &Open,
    runs: &[&Run],
    axis: XAxis,
    hover_x: Option<f64>,
    channels: &[String],
) {
    match hover_x {
        Some(x) => cursor_values(ui, o, runs, axis, x, channels),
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
        let Some(o) = &self.open else {
            ui.centered_and_justified(|ui| {
                ui.label("Pick a recording on the left or use Open file...");
            });
            return;
        };
        let axis = self.settings.axis;
        let runs: Vec<&Run> = o
            .rec
            .runs
            .iter()
            .filter(|r| o.shown[r.index] && !r.phys.is_empty())
            .collect();
        let mut hover = None;
        let mut view = None;
        // Reset every plot in the same frame, then repaint once more so the
        // linked x axes settle without waiting for mouse input.
        let reset = std::mem::take(&mut self.reset_view);
        if reset {
            ui.ctx().request_repaint();
        }
        // Same x range for every plot when showing everything (initially, after a
        // reset or double click): otherwise each plot would fit its own data.
        let full_x = runs
            .iter()
            .filter_map(|r| {
                let xs = x_axis(r, axis);
                Some((*xs.first()?, *xs.last()?))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));

        let link = Id::unique("x-link");
        egui::ScrollArea::vertical()
            .id_salt("plots")
            .show(ui, |ui| {
                // Time lost (+) or gained (-) against the first shown run.
                if let [reference, others @ ..] = runs.as_slice()
                    && !others.is_empty()
                {
                    let resp = Plot::new("delta")
                        .height(PLOT_HEIGHT)
                        .link_axis(link, [true, false])
                        .link_cursor(link, [true, false])
                        .allow_scroll(false)
                        .y_axis_label(format!("Δt vs run {} [s]", reference.index + 1))
                        .y_axis_min_width(60.0)
                        .allow_zoom([true, false])
                        .allow_drag([true, false])
                        .reset_if(reset)
                        .show(ui, |pu| {
                            let mut range = None;
                            for run in others {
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
                                    Line::new(
                                        format!("Run {}", run.index + 1),
                                        PlotPoints::new(pts),
                                    )
                                    .color(run_color(run.index)),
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
                for name in &self.settings.channels {
                    let Some(ci) = o.rec.channel_index(name) else {
                        continue;
                    };
                    let ch = &o.rec.channels[ci];
                    let Some(values) = o.data.get(&ci) else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("decoding {name}..."));
                        });
                        continue;
                    };
                    let label = if ch.unit.is_empty() {
                        ch.name.clone()
                    } else {
                        format!("{} [{}]", ch.name, ch.unit)
                    };
                    // Whole-run value range of the shown runs: zooming and
                    // panning never change the y axis.
                    let range = o.ranges.get(&ci).and_then(|r| {
                        runs.iter()
                            .map(|run| r[run.index])
                            .filter(|(a, b)| a <= b)
                            .reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)))
                    });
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
                            for run in &runs {
                                let xs = x_axis(run, axis);
                                let ys = &values[run.phys.clone()];
                                let pts = decimate(xs, ys, lo, hi, buckets);
                                pu.line(
                                    Line::new(
                                        format!("Run {}", run.index + 1),
                                        PlotPoints::new(pts),
                                    )
                                    .color(run_color(run.index)),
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
        self.receive();
        self.request_missing(ui.ctx());
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("side")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| self.side_panel(ui));
        if self.open.is_some() {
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

fn run_label(run: &Run) -> String {
    match run.clock_zero {
        Some(_) => format!(
            "Run {}: {}  {:.2} km",
            run.index + 1,
            format_clock(run.stage_time),
            run.length / 1000.0
        ),
        None => format!("Run {}: not started", run.index + 1),
    }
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
    nearest_index(x_axis(run, axis), x).map(|i| run.phys.start + i)
}

/// Plot position of a car position `[x, z]` (game coordinates). With game z
/// to the right and x up the map matches the real-world orientation (north
/// up), checked against rally-maps.com for Greece Elatia - Zeli.
fn map_point(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[1]), f64::from(p[0])]
}

/// Track seen from above, one line per run, with the cursor position.
fn map_plot(ui: &mut egui::Ui, rec: &Recording, runs: &[&Run], axis: XAxis, x: Option<f64>) {
    Plot::new("map")
        .height(MAP_HEIGHT)
        .data_aspect(1.0)
        .show_axes([false, false])
        .allow_scroll(false)
        .show(ui, |pu| {
            for run in runs {
                let gfx = &rec.map[run.gfx.clone()];
                let step = gfx.len().div_ceil(MAP_MAX_POINTS).max(1);
                let pts: Vec<[f64; 2]> = gfx.iter().step_by(step).map(|&p| map_point(p)).collect();
                pu.line(
                    Line::new(format!("Run {}", run.index + 1), PlotPoints::new(pts))
                        .color(run_color(run.index)),
                );
                if let Some(p) = x.and_then(|x| car_position(rec, run, axis, x)) {
                    pu.points(
                        Points::new("", vec![p])
                            .radius(5.0)
                            .color(run_color(run.index)),
                    );
                }
            }
        });
}

/// Map position of `run`'s car at plot x `x`.
fn car_position(rec: &Recording, run: &Run, axis: XAxis, x: f64) -> Option<[f64; 2]> {
    let fi = frame_at(run, axis, x)?;
    let gi = nearest_index(&rec.graphics_t, rec.physics_t[fi])?;
    Some(map_point(rec.map[gi]))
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
/// show (the visible distance), always centred on the first shown run's car
/// at the cursor (or at the middle of the visible range).
fn zoom_map_plot(
    ui: &mut egui::Ui,
    rec: &Recording,
    runs: &[&Run],
    axis: XAxis,
    hover_x: Option<f64>,
    view_x: Option<(f64, f64)>,
) {
    let Some(reference) = runs.first() else {
        return;
    };
    let xs = x_axis(reference, axis);
    let (lo, hi) = view_x.unwrap_or((
        xs.first().copied().unwrap_or(0.0),
        xs.last().copied().unwrap_or(0.0),
    ));
    let x = hover_x.unwrap_or((lo + hi) / 2.0);
    let center = car_position(rec, reference, axis, x);
    let half = view_width_m(reference, axis, lo, hi)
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
            for run in runs {
                let gfx = &rec.map[run.gfx.clone()];
                let step = gfx.len().div_ceil(ZOOM_MAP_MAX_POINTS).max(1);
                let pts: Vec<[f64; 2]> = gfx.iter().step_by(step).map(|&p| map_point(p)).collect();
                pu.line(
                    Line::new(format!("Run {}", run.index + 1), PlotPoints::new(pts))
                        .color(run_color(run.index))
                        .width(2.0),
                );
                if let Some(p) = car_position(rec, run, axis, x) {
                    pu.points(
                        Points::new("", vec![p])
                            .radius(6.0)
                            .color(run_color(run.index)),
                    );
                }
            }
        });
}

/// Values of the selected channels at the cursor, one column per run.
fn cursor_values(
    ui: &mut egui::Ui,
    o: &Open,
    runs: &[&Run],
    axis: XAxis,
    x: f64,
    names: &[String],
) {
    let unit = match axis {
        XAxis::Time => "s",
        XAxis::Distance => "m",
    };
    egui::Grid::new("cursor").striped(true).show(ui, |ui| {
        ui.label(format!("at {x:.1} {unit}"));
        for run in runs {
            ui.colored_label(run_color(run.index), format!("Run {}", run.index + 1));
        }
        ui.end_row();
        for name in names {
            let Some(ci) = o.rec.channel_index(name) else {
                continue;
            };
            let Some(values) = o.data.get(&ci) else {
                continue;
            };
            ui.label(name);
            for run in runs {
                match frame_at(run, axis, x) {
                    Some(fi) => ui.monospace(format!("{:>9.2}", values[fi])),
                    None => ui.label("-"),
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
            values[run.phys.clone()]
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
