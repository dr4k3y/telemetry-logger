//! Viewer for `.tlr` recordings: runs (split on restarts), channel plots
//! against time or stage distance with a shared cursor, run overlays (also
//! from several recordings of the same stage) and a track map. Run it after driving; it is not meant to run next to the game.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod corners;
mod files;
mod labels;
mod leaderboard;
mod loading;
mod map;
mod overlay_editor;
mod overlays_tab;
mod panels;
mod playback;
mod plots;
mod recordings_panel;
mod settings;
mod summaries;
mod theme;
mod title_bar;
mod trim;
mod ui_common;
mod update;
mod widget_preview;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};
use tl_analysis::{Channel, Recording, Run};
use tl_widgets::palette;

use crate::corners::CornerSet;
use crate::files::FileEntry;
use crate::labels::run_name;
use crate::leaderboard::BoardChoice;
use crate::loading::{Msg, Open, RunPick};
use crate::overlay_editor::OverlayEditor;
use crate::recordings_panel::{BoardCache, SideView};
use crate::settings::{Outcome, SettingsWindow};
use crate::summaries::{Summary, SummaryWorker};

/// Colours of the runs, from `tl_widgets::palette` (data colours).
const RUN_COLORS: [Color32; 6] = {
    let mut out = [Color32::BLACK; 6];
    let mut i = 0;
    while i < out.len() {
        out[i] = widget_preview::colour32(palette::RUN_COLORS[i]);
        i += 1;
    }
    out
};
/// Name colour of runs that did not reach the finish line.
const UNFINISHED: Color32 = widget_preview::colour32(palette::UNFINISHED);
/// Name colour of the fastest finished run of all open recordings.
const FASTEST: Color32 = widget_preview::colour32(palette::FASTEST);

/// Title of the main window.
const TITLE: &str = "Telemetry viewer";

fn main() -> eframe::Result {
    use tl_settings::applog::{AppLog, log_panics};
    log_panics(AppLog::path_for("viewer"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            // Our own title bar in the theme (`title_bar`), as the overlay
            // editor has.
            .with_decorations(false)
            .with_inner_size([1400.0, 900.0]),
        ..Default::default()
    };
    // The first file is opened, the others are added for comparison.
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| {
            widget_preview::install_segoe_fonts(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(Viewer::new(cc, paths)))
        }),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum XAxis {
    Time,
    Distance,
}

/// State remembered between sessions.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct ViewerState {
    folder: Option<PathBuf>,
    /// Ticked channels per game id (channel names differ between games).
    game_channels: HashMap<String, Vec<String>>,
    axis: XAxis,
    show_map: bool,
    /// Game whose recordings are listed (`None`: all games).
    game_filter: Option<String>,
    /// List shown in the recordings panel.
    side_view: SideView,
    /// Game of the leaderboard (`None`: follow the open recording).
    board_game: Option<String>,
    /// Stage and car filter of the leaderboard, per game id.
    boards: HashMap<String, BoardChoice>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            folder: None,
            game_channels: HashMap::new(),
            axis: XAxis::Distance,
            show_map: true,
            game_filter: None,
            side_view: SideView::default(),
            board_game: None,
            boards: HashMap::new(),
        }
    }
}

/// A run ticked for display, with the recording it comes from.
struct Shown<'a> {
    open: &'a Open,
    run: &'a Run,
    color: Color32,
    name: String,
}

struct Viewer {
    settings: ViewerState,
    /// Recordings in the folder (kept until a new listing arrives).
    files: Vec<FileEntry>,
    /// Sequence number of the latest folder listing started.
    list_seq: u64,
    /// A folder listing is running in the background.
    listing: bool,
    /// Summaries of the listed recordings, filled in by `summary_worker`.
    summaries: HashMap<PathBuf, Summary>,
    /// Summaries known and files listed.
    summary_progress: (usize, usize),
    /// Bumped on every change of `summaries`.
    summary_gen: u64,
    summary_worker: SummaryWorker,
    /// Leaderboard lists, made again when their inputs change.
    board: BoardCache,
    /// Local UTC offset in seconds, read once at start.
    utc_offset_s: i64,
    /// Open recordings; the first one decides the stage, the others are
    /// recordings of the same stage added for comparison.
    opens: Vec<Open>,
    /// Recordings being opened: path, whether it is added to the open ones, and the run to show.
    loading: Vec<(PathBuf, bool, Option<RunPick>)>,
    /// Recordings to add once the recording opened alone has loaded (it
    /// decides the stage, and would otherwise replace them).
    queued: Vec<(PathBuf, Option<RunPick>)>,
    error: Option<String>,
    filter: String,
    /// Cursor position on the x axis (from the previous frame).
    hover_x: Option<f64>,
    /// Visible x range of the plots (from the previous frame).
    view_x: Option<(f64, f64)>,
    /// Reset the plots to the whole run on the next frame (new file or x axis).
    reset_view: bool,
    /// Corners of the reference run.
    corners: Option<CornerSet>,
    /// Selected corner (index into its list); `None` shows the whole run.
    selected_corner: Option<usize>,
    /// Plot x range to zoom to on the next frame (set by a corner selection).
    zoom_to: Option<(f64, f64)>,
    /// Real-time playback along the time axis.
    playback: playback::Playback,
    /// Channel whose plot is being dragged by its handle to a new place.
    plot_drag: Option<String>,
    /// Plot lines kept between frames (see `plots::LineCache`).
    lines: plots::LineCache,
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
    overlay_editor: OverlayEditor,
    updater: update::Updater,
}

impl Viewer {
    fn new(cc: &eframe::CreationContext<'_>, paths: Vec<PathBuf>) -> Self {
        let settings: ViewerState = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        let (tx, rx) = channel();
        let summary_worker =
            SummaryWorker::start(tx.clone(), cc.egui_ctx.clone(), summaries::cache_path());
        let mut v = Self::base(
            tx,
            rx,
            settings,
            summary_worker,
            update::Updater::start(&cc.egui_ctx),
        );
        v.utc_offset_s = labels::local_offset_s();
        let folder = v
            .settings
            .folder
            .take()
            .unwrap_or_else(files::logger_output_dir);
        v.set_folder(folder, &cc.egui_ctx);
        for (i, p) in paths.into_iter().enumerate() {
            v.open_file(&cc.egui_ctx, p, i > 0);
        }
        v
    }

    /// A viewer showing `opens`, with no folder listing and no update check
    /// (for the benchmark). `channels` are the ticked channel names.
    #[cfg(test)]
    fn for_bench(opens: Vec<Open>, channels: Vec<String>) -> Self {
        let (tx, rx) = channel();
        let catalog = opens
            .first()
            .map(|o| o.rec.channels.clone())
            .unwrap_or_default();
        Self {
            opens,
            catalog,
            channels,
            ..Self::base(
                tx,
                rx,
                ViewerState::default(),
                SummaryWorker::idle(),
                update::Updater::idle(),
            )
        }
    }

    /// A viewer with nothing open and nothing listed; the parts that differ
    /// between the app and the benchmark are passed in.
    fn base(
        tx: Sender<Msg>,
        rx: Receiver<Msg>,
        settings: ViewerState,
        summary_worker: SummaryWorker,
        updater: update::Updater,
    ) -> Self {
        Self {
            files: Vec::new(),
            list_seq: 0,
            listing: false,
            summaries: HashMap::new(),
            summary_progress: (0, 0),
            summary_gen: 0,
            summary_worker,
            board: BoardCache::default(),
            utc_offset_s: 0,
            settings,
            opens: Vec::new(),
            loading: Vec::new(),
            queued: Vec::new(),
            error: None,
            filter: String::new(),
            hover_x: None,
            view_x: None,
            reset_view: false,
            corners: None,
            selected_corner: None,
            zoom_to: None,
            playback: playback::Playback::default(),
            plot_drag: None,
            lines: plots::LineCache::default(),
            tx,
            rx,
            catalog: Vec::new(),
            game: None,
            channels: Vec::new(),
            run_noun: "Run",
            settings_window: SettingsWindow::new(),
            overlay_editor: OverlayEditor::new(),
            updater,
        }
    }

    /// List the recordings in `dir`. A game's subfolder (`...\ACR`) lists
    /// the folder above it with that game selected, so switching games is
    /// one click instead of another folder.
    fn set_folder(&mut self, dir: PathBuf, ctx: &egui::Context) {
        let (root, game) = files::root_and_game(&dir);
        if let Some(g) = game {
            self.settings.game_filter = Some(g.to_string());
        }
        self.settings.folder = Some(root);
        self.list_folder(ctx);
    }

    /// Read the recordings folder on a background thread; the list is
    /// replaced when the result arrives (see `Viewer::receive`).
    fn list_folder(&mut self, ctx: &egui::Context) {
        let Some(root) = self.settings.folder.clone() else {
            return;
        };
        self.list_seq += 1;
        self.listing = true;
        let (seq, tx, ctx) = (self.list_seq, self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let files = files::list(&root);
            // The receiver is gone only when the viewer closes: nothing to do then.
            let _ = tx.send(Msg::Listed { seq, files });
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
        // Opening another game's recording (e.g. with Open file...) shows that
        // game's recordings in the list.
        if self
            .settings
            .game_filter
            .as_deref()
            .is_some_and(|f| f != rec.game())
            && tl_games::get(rec.game()).is_some()
        {
            self.settings.game_filter = Some(rec.game().to_string());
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

    /// Stage of the open recordings (the first one decides).
    fn stage(&self) -> Option<String> {
        self.opens.first().and_then(|o| o.rec.stage())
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

    /// Draws one frame into `ui`. Also used by the headless benchmark.
    fn draw(&mut self, ui: &mut egui::Ui) {
        self.receive(ui.ctx());
        self.update_corners();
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

        self.settings_window.set_open_cars(
            self.opens
                .iter()
                .map(|o| (o.rec.game().to_string(), o.rec.car().to_string())),
        );
        match self.settings_window.show(ui.ctx()) {
            Outcome::None => {}
            Outcome::Saved { old, new } => {
                // Follow the logger to its new folder unless another one was chosen here.
                let old_root = files::root_and_game(&old).0;
                if self.settings.folder.is_none()
                    || self.settings.folder.as_ref() == Some(&old_root)
                {
                    self.set_folder(new, ui.ctx());
                }
            }
            Outcome::Trimmed { changed } => {
                // Recordings that were trimmed or deleted are closed; the list is re-read.
                let before = self.opens.len();
                self.opens.retain(|o| !changed.contains(&o.rec.path));
                if self.opens.len() != before {
                    self.reset_view = true;
                    self.view_x = None;
                }
                self.list_folder(ui.ctx());
            }
        }
        self.overlay_editor_frame(ui.ctx());
    }

    /// Opens the overlay editor when the Overlays tab asked for it, draws
    /// it, and takes a widget it saved into the settings draft.
    fn overlay_editor_frame(&mut self, ctx: &egui::Context) {
        if let Some((widget, next_id)) = self.settings_window.take_editor_request() {
            self.overlay_editor
                .open(self.settings_window.path(), widget, next_id);
        }
        if self.overlay_editor.is_open()
            && let Some(id) = self.overlay_editor.show(ctx)
        {
            self.settings_window.reload_widget(id);
        }
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The window has no Windows frame: our title bar, the content inset
        // by the resize band, then resizing at the edges.
        let (window, mut content) = title_bar::content_ui(ui);
        title_bar::show(&mut content, "viewer_title", TITLE);
        self.draw(&mut content);
        title_bar::edges(ui, window);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.store_channels();
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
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
