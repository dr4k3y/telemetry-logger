//! Preview data for the editor: animated sample values, or the values of a
//! recording at a cursor time.
//!
//! [`RecordingValues`] answers the builder's [`Values`] questions from
//! decoded columns of one recording. Which channels a widget needs, and
//! decoding them, happens on background threads ([`Preview`]); nothing is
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
use tl_widgets::eval::{
    History, computed_index, computed_value, eval_in_order, graph_histories, history_of, time_back,
    update_histories, whole_steps,
};
use tl_widgets::{CompiledWidget, SampleValues, Source, Values, Widget};

use super::picker::formula_text;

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

/// Index of the frame whose time is nearest to `t` (the earlier one on a
/// tie). `None` without frames.
pub fn nearest_frame(frame_t: &[f64], t: f64) -> Option<usize> {
    let n = frame_t.len();
    if n == 0 {
        return None;
    }
    let i = frame_t.partition_point(|&x| x < t);
    Some(if i == 0 {
        0
    } else if i == n {
        n - 1
    } else if t - frame_t[i - 1] <= frame_t[i] - t {
        i - 1
    } else {
        i
    })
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

// ---------------------------------------------------------------------------
// Values of a recording

/// A decoded channel of the recording, by the name the channel list gives it.
struct Column {
    name: String,
    /// One value per frame; `None` until decoded.
    values: Option<Vec<f32>>,
}

/// A leaf source of the widget and the column that serves it.
struct Leaf {
    source: Source,
    /// Index into `RecordingValues::columns`, `None` when the recording has
    /// no channel for the source.
    column: Option<usize>,
}

/// Where the values of one history come from, found once in `set_widget`.
enum Slot {
    /// A leaf source: its column, if it has one.
    Column(Option<usize>),
    /// A computed channel: its place in the evaluation order, if it has one.
    Computed(Option<usize>),
}

/// The finite value of `column` at frame `f`.
fn column_value(columns: &[Column], column: Option<usize>, f: usize) -> Option<f32> {
    let values = columns.get(column?)?.values.as_ref()?;
    values.get(f).copied().filter(|v| v.is_finite())
}

/// Value of the leaf source `s` at frame `f`.
fn leaf_value(leaves: &[Leaf], columns: &[Column], s: &Source, f: usize) -> Option<f32> {
    let leaf = leaves.iter().find(|l| &l.source == s)?;
    column_value(columns, leaf.column, f)
}

/// The values of one widget's sources in a recording, at a cursor time.
///
/// Every source gets the value of the frame nearest to the cursor. Computed
/// channels are evaluated from those with the widget's own formulas. Graph
/// sources get the last `seconds` before the cursor, sampled at the widget's
/// redraw rate.
pub struct RecordingValues {
    frame_t: Vec<f64>,
    /// Channels seen so far, decoded or not. Only grows, so an index stays
    /// valid.
    columns: Vec<Column>,
    compiled: CompiledWidget,
    leaves: Vec<Leaf>,
    redraw_hz: u8,
    cursor: f64,
    /// Frame nearest to the cursor.
    frame: Option<usize>,
    /// Values of the computed channels at the cursor, in `compiled.order()`.
    computed: Vec<Option<f32>>,
    /// The same for another frame, while filling histories.
    scratch: Vec<Option<f32>>,
    histories: Vec<History>,
    /// One per history.
    slots: Vec<Slot>,
    /// The values must be made again for the cursor.
    stale: bool,
}

impl RecordingValues {
    /// Values for a recording whose frames are at `frame_t` (seconds,
    /// ascending). The cursor is at the first frame.
    pub fn new(frame_t: Vec<f64>) -> Self {
        let cursor = frame_t.first().copied().unwrap_or(0.0);
        Self {
            frame_t,
            columns: Vec::new(),
            compiled: CompiledWidget::default(),
            leaves: Vec::new(),
            redraw_hz: 1,
            cursor,
            frame: None,
            computed: Vec::new(),
            scratch: Vec::new(),
            histories: Vec::new(),
            slots: Vec::new(),
            stale: true,
        }
    }

    /// First and last frame time.
    pub fn span(&self) -> (f64, f64) {
        match (self.frame_t.first(), self.frame_t.last()) {
            (Some(&a), Some(&b)) => (a, b),
            _ => (0.0, 0.0),
        }
    }

    pub fn cursor(&self) -> f64 {
        self.cursor
    }

    /// Index of the column `name`; a new, undecoded one when it is not known.
    fn column_index(&mut self, name: String) -> usize {
        match self.columns.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                self.columns.push(Column { name, values: None });
                self.columns.len() - 1
            }
        }
    }

    /// Takes over a (changed) widget: finds its leaf sources, resolves each
    /// to a channel with `resolve` and then to a column, and sizes the
    /// histories. Decoded columns are kept.
    pub fn set_widget(&mut self, w: &Widget, resolve: &dyn Fn(&Source) -> Option<String>) {
        let (compiled, _errors) = w.compile();
        let mut leaves = Vec::new();
        for source in compiled.leaf_sources(w) {
            let column = resolve(&source).map(|name| self.column_index(name));
            leaves.push(Leaf { source, column });
        }
        let n = compiled.order().len();
        self.computed = vec![None; n];
        self.scratch = vec![None; n];
        self.redraw_hz = w.redraw_hz.max(1);
        self.histories = graph_histories(w, f32::from(self.redraw_hz));
        self.slots = self
            .histories
            .iter()
            .map(|h| match &h.source {
                Source::Computed(name) => Slot::Computed(computed_index(compiled.order(), name)),
                other => Slot::Column(
                    leaves
                        .iter()
                        .find(|l| &l.source == other)
                        .and_then(|l| l.column),
                ),
            })
            .collect();
        self.compiled = compiled;
        self.leaves = leaves;
        self.stale = true;
    }

    /// Channels the widget needs that have no decoded column yet.
    pub fn missing(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in &self.leaves {
            if let Some(c) = l.column.map(|i| &self.columns[i])
                && c.values.is_none()
                && !out.contains(&c.name)
            {
                out.push(c.name.clone());
            }
        }
        out
    }

    /// Leaf sources that have no channel in the recording.
    pub fn unresolved(&self) -> Vec<&Source> {
        self.leaves
            .iter()
            .filter(|l| l.column.is_none())
            .map(|l| &l.source)
            .collect()
    }

    /// Number of leaf sources the widget needs.
    pub fn leaf_count(&self) -> usize {
        self.leaves.len()
    }

    /// Stores a decoded column. Fails (and stores nothing) unless it has a
    /// value for every frame: the file may have changed on disk.
    pub fn insert_column(&mut self, name: String, values: Vec<f32>) -> bool {
        if values.len() != self.frame_t.len() {
            return false;
        }
        let i = self.column_index(name);
        self.columns[i].values = Some(values);
        self.stale = true;
        true
    }

    /// Moves the cursor to `t` (clamped to the recording) and makes the
    /// values and histories for it. Does nothing when nothing changed; does
    /// not allocate once the histories have their size.
    ///
    /// A move forward by whole samples (at the widget's redraw rate) keeps
    /// the older history values and makes only the new ones. Any other move,
    /// a new widget or a new column makes them all. The result is the same
    /// either way, up to which frame a history time right between two frames
    /// picks.
    pub fn set_cursor(&mut self, t: f64) {
        let (a, b) = self.span();
        let t = if t.is_nan() { a } else { t.clamp(a, b) };
        if !self.stale && t == self.cursor {
            return;
        }
        let hz = f64::from(self.redraw_hz);
        let steps = if self.stale {
            None
        } else {
            whole_steps(self.cursor, t, hz)
        };
        self.cursor = t;
        self.stale = false;
        self.frame = nearest_frame(&self.frame_t, t);
        let Self {
            frame_t,
            columns,
            compiled,
            leaves,
            computed,
            scratch,
            histories,
            slots,
            frame,
            ..
        } = self;
        let order = compiled.order();
        match *frame {
            Some(f) => eval_in_order(order, &|s| leaf_value(leaves, columns, s, f), computed),
            None => computed.fill(None),
        }
        // The `back` the frame below is for, and that frame.
        let mut at: (usize, Option<usize>) = (usize::MAX, None);
        // The frame whose computed channels are in `scratch`.
        let mut evaluated = None;
        update_histories(histories, steps, &mut |back, h| {
            if at.0 != back {
                // Nothing before the first frame.
                let ti = time_back(t, back, hz).max(a);
                at = (back, nearest_frame(frame_t, ti));
            }
            let f = at.1?;
            match &slots[h] {
                Slot::Column(c) => column_value(columns, *c, f),
                Slot::Computed(k) => {
                    if evaluated != Some(f) {
                        eval_in_order(order, &|s| leaf_value(leaves, columns, s, f), scratch);
                        evaluated = Some(f);
                    }
                    scratch[(*k)?]
                }
            }
        });
    }
}

impl Values for RecordingValues {
    fn get(&self, s: &Source) -> Option<f32> {
        let f = self.frame?;
        match s {
            Source::Computed(name) => computed_value(self.compiled.order(), &self.computed, name),
            other => leaf_value(&self.leaves, &self.columns, other, f),
        }
    }

    fn history(&self, s: &Source) -> &[f32] {
        history_of(&self.histories, s)
    }
}

// ---------------------------------------------------------------------------
// Loading and playback

/// What the background threads send back.
enum Msg {
    Opened {
        generation: u64,
        result: Result<Box<Opened>, String>,
    },
    Columns {
        generation: u64,
        names: Vec<String>,
        result: Result<Vec<Vec<f32>>, String>,
    },
}

/// A recording opened on a background thread.
struct Opened {
    path: PathBuf,
    game: String,
    channels: Vec<Channel>,
    frame_t: Vec<f64>,
    source: ChannelSource,
    /// Channels decoded while opening, by name.
    columns: Vec<(String, Vec<f32>)>,
}

/// Opens `path` and decodes the channels `leaves` need in the same pass.
fn open_for_preview(path: &Path, leaves: &[Source]) -> Result<Opened, String> {
    let game = tl_games::game_of(path).map_err(|e| format!("{e:#}"))?;
    let mut preload: Vec<String> = Vec::new();
    for s in leaves {
        if let Some(n) = s.channel_name(game.id, &|c| game.decoder.common_channel(c))
            && !preload.iter().any(|p| p == n)
        {
            preload.push(n.to_string());
        }
    }
    let (rec, cols) = tl_games::open_recording(path, &preload).map_err(|e| format!("{e:#}"))?;
    let tl_analysis::Recording {
        channels,
        frame_t,
        source,
        ..
    } = rec;
    let columns = cols
        .into_iter()
        .filter_map(|(i, v)| Some((channels.get(i)?.name.clone(), v)))
        .collect();
    Ok(Opened {
        path: path.to_path_buf(),
        game: game.id.to_string(),
        channels,
        frame_t,
        source,
        columns,
    })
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

    /// Handles what the background threads sent.
    fn poll(&mut self, ctx: &egui::Context, widget: &Widget) -> Option<String> {
        let mut loaded = None;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Opened { generation, result } if generation == self.generation => {
                    self.loading = None;
                    match result {
                        Ok(o) => {
                            loaded = self.install(*o, widget);
                            self.request_missing(ctx);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Msg::Columns {
                    generation,
                    names,
                    result,
                } if generation == self.generation => {
                    let Some(rec) = &mut self.rec else { continue };
                    for n in &names {
                        rec.pending.remove(n);
                    }
                    match result {
                        Ok(cols) => {
                            for (n, v) in names.into_iter().zip(cols) {
                                if !rec.values.insert_column(n.clone(), v) {
                                    rec.failed.insert(n);
                                    self.error = Some(format!(
                                        "{} changed on disk; pick it again",
                                        rec.name
                                    ));
                                }
                            }
                        }
                        Err(e) => {
                            rec.failed.extend(names);
                            self.error = Some(e);
                        }
                    }
                }
                // Of a file picked before the current one.
                _ => {}
            }
        }
        loaded
    }

    /// Makes an opened recording the preview data.
    fn install(&mut self, o: Opened, widget: &Widget) -> Option<String> {
        let Some(game) = tl_games::get(&o.game) else {
            self.error = Some(format!("recordings of game '{}' are not supported", o.game));
            return None;
        };
        let mut values = RecordingValues::new(o.frame_t);
        let mut failed = HashSet::new();
        for (n, v) in o.columns {
            if !values.insert_column(n.clone(), v) {
                failed.insert(n);
            }
        }
        let name = o
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.cursor = values.span().0;
        let mut rec = Loaded {
            name,
            game,
            channels: o.channels,
            source: o.source,
            values,
            pending: HashSet::new(),
            failed,
        };
        rec.set_widget(widget);
        self.last_dir = o.path.parent().map(Path::to_path_buf);
        self.rec = Some(rec);
        self.data = Data::Recording;
        self.playing = false;
        self.last_tick = None;
        self.error = None;
        Some(game.id.to_string())
    }

    /// Starts decoding the channels the widget needs that are not decoded
    /// (and not being decoded) yet.
    fn request_missing(&mut self, ctx: &egui::Context) {
        let Some(rec) = &mut self.rec else { return };
        let names: Vec<String> = rec
            .values
            .missing()
            .into_iter()
            .filter(|n| !rec.pending.contains(n) && !rec.failed.contains(n))
            .collect();
        if names.is_empty() {
            return;
        }
        let channels: Vec<Channel> = names
            .iter()
            .filter_map(|n| rec.channels.iter().find(|c| &c.name == n).cloned())
            .collect();
        if channels.len() != names.len() {
            return; // cannot happen: resolved names come from the channel list
        }
        rec.pending.extend(names.iter().cloned());
        let (src, tx, generation, ctx) = (
            rec.source.clone(),
            self.tx.clone(),
            self.generation,
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let result = src.load(&channels).map_err(|e| format!("{e:#}"));
            // The receiver is gone only when the editor closes.
            let _ = tx.send(Msg::Columns {
                generation,
                names,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Opens `path` on a background thread.
    fn load(&mut self, ctx: &egui::Context, path: PathBuf, widget: &Widget) {
        self.generation += 1;
        self.loading = Some(path.clone());
        self.error = None;
        let leaves = widget.compile().0.leaf_sources(widget);
        let (tx, generation, ctx) = (self.tx.clone(), self.generation, ctx.clone());
        std::thread::spawn(move || {
            let result = open_for_preview(&path, &leaves).map(Box::new);
            // The receiver is gone only when the editor closes.
            let _ = tx.send(Msg::Opened { generation, result });
            ctx.request_repaint();
        });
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
    use tl_analysis::{CommonChannel, ValueKind};
    use tl_widgets::eval::{history_len, history_time};
    use tl_widgets::{Computed, Element, ElementKind, GraphLine, Rgb, TimingValue, URect};

    use super::*;

    /// The channel of `channels` that serves `source` in ACR, as
    /// `Loaded::set_widget` resolves it.
    fn resolve_leaf(source: &Source, channels: &[Channel]) -> Option<String> {
        source
            .find_channel("acr", &common, channels)
            .map(|c| c.name.clone())
    }

    fn common(c: CommonChannel) -> Option<&'static str> {
        match c {
            CommonChannel::Speed => Some("speed_kmh"),
            CommonChannel::Throttle => Some("gas"),
            CommonChannel::Brake => Some("brake"),
            CommonChannel::Rpm => Some("rpms"),
            // Mapped by the game, but not in the recording.
            CommonChannel::Fuel => Some("fuel_elsewhere"),
            _ => None,
        }
    }

    fn channel(name: &str) -> Channel {
        Channel {
            page: "physics",
            group: "g",
            name: name.to_string(),
            offset: 0,
            kind: ValueKind::F32,
            unit: "",
            scale: 1.0,
            add: 0.0,
        }
    }

    fn com(c: CommonChannel) -> Source {
        Source::Common(c)
    }

    fn game_channel(game: &str, name: &str) -> Source {
        Source::Channel {
            game: game.into(),
            name: name.into(),
        }
    }

    #[test]
    fn leaves_resolve_to_channels_of_the_recording() {
        let channels = [
            channel("speed_kmh"),
            channel("gas"),
            channel("wheel_load FL"),
        ];
        let r = |s: &Source| resolve_leaf(s, &channels);
        // Common channels go through the game's mapping.
        assert_eq!(r(&com(CommonChannel::Speed)).as_deref(), Some("speed_kmh"));
        assert_eq!(r(&com(CommonChannel::Throttle)).as_deref(), Some("gas"));
        // Mapped, but not in the recording (another page).
        assert_eq!(r(&com(CommonChannel::Fuel)), None);
        // The game does not map it.
        assert_eq!(r(&com(CommonChannel::Steering)), None);
        // Game channels of the recording's game.
        assert_eq!(
            r(&game_channel("acr", "wheel_load FL")).as_deref(),
            Some("wheel_load FL")
        );
        // Another game, an unknown name, and sources no channel serves.
        assert_eq!(r(&game_channel("lmu", "wheel_load FL")), None);
        assert_eq!(r(&game_channel("acr", "no such channel")), None);
        assert_eq!(r(&Source::Computed("x".into())), None);
        assert_eq!(r(&Source::Timing(TimingValue::Delta)), None);
        // The name alone does not need the channel list.
        assert_eq!(
            com(CommonChannel::Fuel).channel_name("acr", &common),
            Some("fuel_elsewhere")
        );
    }

    #[test]
    fn the_nearest_frame_is_found() {
        let t = [1.0, 2.0, 4.0];
        assert_eq!(nearest_frame(&[], 1.0), None);
        assert_eq!(nearest_frame(&t, 0.0), Some(0));
        assert_eq!(nearest_frame(&t, 1.0), Some(0));
        assert_eq!(nearest_frame(&t, 1.4), Some(0));
        assert_eq!(nearest_frame(&t, 1.6), Some(1));
        // A tie takes the earlier frame.
        assert_eq!(nearest_frame(&t, 3.0), Some(1));
        assert_eq!(nearest_frame(&t, 3.1), Some(2));
        assert_eq!(nearest_frame(&t, 99.0), Some(2));
        assert_eq!(nearest_frame(&[5.0], 1.0), Some(0));
    }

    #[test]
    fn history_sizes_and_times() {
        // As `set_widget` sizes them: at the redraw rate, at least 1 Hz.
        let len = |seconds: f32, hz: u8| history_len(seconds, f32::from(hz.max(1)));
        assert_eq!(len(5.0, 20), 100);
        assert_eq!(len(0.0, 20), 2);
        assert_eq!(len(0.01, 0), 2);
        assert_eq!(len(10_000.0, 20), 1800);
        assert_eq!(len(f32::NAN, 20), 2);
        // As `set_cursor` samples them: the last value is at the cursor, the
        // others step back at `hz`, and nothing is before the start of the
        // recording.
        let time = |t: f64, start: f64, i: usize, n: usize, hz: u8| {
            history_time(t, i, n, f64::from(hz.max(1))).max(start)
        };
        assert_eq!(time(10.0, 0.0, 99, 100, 20), 10.0);
        assert_eq!(time(10.0, 0.0, 98, 100, 20), 9.95);
        assert_eq!(time(10.0, 0.0, 0, 100, 20), 10.0 - 99.0 / 20.0);
        assert_eq!(time(1.0, 0.5, 0, 100, 20), 0.5);
    }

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

    fn graph(source: Source, seconds: f32) -> Element {
        Element {
            rect: URect::default(),
            kind: ElementKind::Graph {
                sources: vec![GraphLine {
                    source,
                    color: Rgb::WHITE,
                    width: 1.0,
                }],
                seconds,
                min: 0.0,
                max: 100.0,
                grid: false,
            },
        }
    }

    /// A recording of 101 frames at 10 Hz: speed = 10 * t, gas = t.
    fn recording(w: &Widget) -> RecordingValues {
        let frame_t: Vec<f64> = (0..=100).map(|i| f64::from(i) / 10.0).collect();
        let speed: Vec<f32> = frame_t.iter().map(|&t| 10.0 * t as f32).collect();
        let gas: Vec<f32> = frame_t.iter().map(|&t| t as f32).collect();
        let mut v = RecordingValues::new(frame_t);
        assert!(v.insert_column("speed_kmh".into(), speed));
        assert!(v.insert_column("gas".into(), gas));
        let channels = [channel("speed_kmh"), channel("gas"), channel("brake")];
        v.set_widget(w, &|s| resolve_leaf(s, &channels));
        v
    }

    fn widget(computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
        Widget {
            redraw_hz: 10,
            computed: computed
                .iter()
                .map(|(n, f)| Computed {
                    name: n.to_string(),
                    formula: f.to_string(),
                })
                .collect(),
            elements,
            ..Widget::default()
        }
    }

    #[test]
    fn values_follow_the_cursor() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = recording(&w);
        v.set_cursor(3.04);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(30.0));
        assert_eq!(
            v.get(&com(CommonChannel::Throttle)),
            None,
            "not in the widget"
        );
        // Outside the recording the cursor is clamped.
        v.set_cursor(1e9);
        assert_eq!(v.cursor(), 10.0);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(100.0));
        v.set_cursor(-5.0);
        assert_eq!(v.cursor(), 0.0);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(0.0));
        // Sources without data.
        assert_eq!(v.get(&Source::Timing(TimingValue::Delta)), None);
        assert_eq!(v.get(&game_channel("lmu", "x")), None);
    }

    #[test]
    fn histories_sample_the_window_before_the_cursor() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = recording(&w);
        let s = com(CommonChannel::Speed);
        v.set_cursor(5.0);
        // 1 s at 10 Hz: ten values, oldest first, the last at the cursor.
        let h = v.history(&s);
        assert_eq!(h.len(), 10);
        let expect: Vec<f32> = (0..10).map(|i| 41.0 + 1.0 * i as f32 * 1.0).collect();
        for (a, b) in h.iter().zip(&expect) {
            assert!((a - b).abs() < 1e-3, "{h:?}");
        }
        assert_eq!(h.last().copied(), v.get(&s));
        // Near the start the window is clamped to the first frame.
        v.set_cursor(0.3);
        let h = v.history(&s);
        assert_eq!(h.len(), 10);
        assert_eq!(&h[..7], &[0.0; 7]);
        assert_eq!(h[9], 3.0);
        assert!(h.windows(2).all(|p| p[0] <= p[1]), "{h:?}");
        // A source without a graph has no history.
        assert!(v.history(&com(CommonChannel::Throttle)).is_empty());
    }

    #[test]
    fn histories_keep_their_buffers_when_the_cursor_moves() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 2.0)]);
        let mut v = recording(&w);
        let s = com(CommonChannel::Speed);
        v.set_cursor(2.0);
        let (ptr, len) = (v.history(&s).as_ptr(), v.history(&s).len());
        v.set_cursor(6.0);
        assert_eq!(v.history(&s).as_ptr(), ptr);
        assert_eq!(v.history(&s).len(), len);
    }

    /// A widget with leaf and computed graphs of different lengths.
    fn busy_widget() -> Widget {
        widget(
            &[("kms", "speed / 3.6"), ("net", "kms - gas")],
            vec![
                graph(com(CommonChannel::Speed), 1.5),
                graph(Source::Computed("net".into()), 0.8),
                graph(Source::Computed("kms".into()), 2.0),
                graph(Source::Computed("nope".into()), 1.0),
                graph(Source::Timing(TimingValue::Delta), 1.0),
            ],
        )
    }

    /// Asserts that `a` and `b` give the same values and histories.
    fn assert_same(a: &RecordingValues, b: &RecordingValues, sources: &[Source]) {
        assert_eq!(a.cursor(), b.cursor());
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        for s in sources {
            assert_eq!(a.get(s), b.get(s), "{s:?} at {}", a.cursor());
            assert_eq!(
                bits(a.history(s)),
                bits(b.history(s)),
                "{s:?} at {}",
                a.cursor()
            );
        }
    }

    #[test]
    fn moving_on_equals_a_full_rebuild() {
        let w = busy_widget();
        let sources = [
            com(CommonChannel::Speed),
            Source::Computed("net".into()),
            Source::Computed("kms".into()),
            Source::Computed("nope".into()),
            Source::Timing(TimingValue::Delta),
        ];
        // Frames are at 10 Hz and the widget redraws at 10 Hz, so a whole
        // step is 0.1 s. The cursors are off the frames, so that no history
        // time is between two frames.
        let mut moves = vec![2.03, 2.13, 2.23, 2.33, 2.43, 2.63, 2.93];
        // More steps than a history holds, a jump, a seek back.
        moves.extend([2.93 + 25.0 * 0.1, 7.77, 4.02, 4.02]);
        // A part of a step, steps again, near the start and the end.
        moves.extend([4.07, 4.17, 4.27]);
        moves.extend((0..8).map(|i| 0.03 + f64::from(i) * 0.1));
        moves.extend((0..8).map(|i| 9.53 + f64::from(i) * 0.1));
        moves.extend([-5.0, 1e9]);
        let mut v = recording(&w);
        for &t in &moves {
            v.set_cursor(t);
            let mut fresh = recording(&w);
            fresh.set_cursor(t);
            assert_same(&v, &fresh, &sources);
        }
    }

    #[test]
    fn whole_steps_keep_the_older_values() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 2.0)]);
        let s = com(CommonChannel::Speed);
        let mut v = recording(&w);
        v.set_cursor(5.03);
        // Mark an old value: a move of two steps shifts it by two places.
        v.histories[0].values[10] = 12345.0;
        v.set_cursor(5.23);
        assert_eq!(v.history(&s)[8], 12345.0);
        // Any other move, or new data, makes everything again.
        v.set_cursor(5.28);
        assert!(!v.history(&s).contains(&12345.0));
        v.set_cursor(5.38);
        v.histories[0].values[10] = 12345.0;
        assert!(v.insert_column("brake".into(), vec![0.5; 101]));
        v.set_cursor(5.48);
        assert!(!v.history(&s).contains(&12345.0));
    }

    #[test]
    fn leaves_resolve_to_columns_once() {
        let w = widget(
            &[("net", "speed - brake")],
            vec![graph(Source::Computed("net".into()), 1.0)],
        );
        let mut v = recording(&w);
        // `brake` is in the channel list, not decoded; it keeps its place
        // when decoded later and when the widget changes.
        assert_eq!(v.missing(), ["brake"]);
        let n = v.columns.len();
        assert!(v.insert_column("brake".into(), vec![1.0; 101]));
        assert_eq!(v.columns.len(), n);
        assert!(v.missing().is_empty());
        let channels = [channel("speed_kmh"), channel("gas"), channel("brake")];
        v.set_widget(&w, &|s| resolve_leaf(s, &channels));
        assert_eq!(v.columns.len(), n);
        assert!(v.missing().is_empty());
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), Some(19.0));
    }

    #[test]
    fn computed_channels_are_evaluated_over_recorded_values() {
        let w = widget(
            &[
                ("kms", "speed / 3.6"),
                ("twice", "kms * 2"),
                ("bad", "nope"),
            ],
            vec![
                graph(Source::Computed("kms".into()), 1.0),
                graph(Source::Computed("twice".into()), 1.0),
            ],
        );
        let mut v = recording(&w);
        v.set_cursor(3.6);
        let kms = v.get(&Source::Computed("kms".into())).expect("kms");
        assert!((kms - 10.0).abs() < 1e-4, "{kms}");
        let twice = v.get(&Source::Computed("twice".into())).expect("twice");
        assert!((twice - 20.0).abs() < 1e-4, "{twice}");
        assert_eq!(v.get(&Source::Computed("bad".into())), None);
        // Histories of computed channels use the values of the past frames.
        let h = v.history(&Source::Computed("kms".into()));
        assert_eq!(h.len(), 10);
        assert!((h[9] - 10.0).abs() < 1e-4);
        assert!((h[0] - 10.0 * (2.7 / 3.6)).abs() < 1e-3, "{h:?}");
        assert!(h.windows(2).all(|p| p[0] <= p[1]), "{h:?}");
    }

    #[test]
    fn a_computed_channel_without_data_has_no_value() {
        // `brake` is in the channel list but has not been decoded.
        let w = widget(
            &[("net", "throttle - brake")],
            vec![graph(Source::Computed("net".into()), 1.0)],
        );
        let mut v = recording(&w);
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), None);
        assert_eq!(v.missing(), ["brake"]);
        // Decoding it makes the value appear.
        assert!(v.insert_column("brake".into(), vec![0.5; 101]));
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), Some(1.5));
        assert!(v.missing().is_empty());
    }

    #[test]
    fn missing_and_unresolved_sources_are_listed() {
        let w = widget(
            &[("a", "speed + fuel")],
            vec![
                graph(Source::Computed("a".into()), 1.0),
                graph(Source::Timing(TimingValue::Delta), 1.0),
            ],
        );
        let v = recording(&w);
        // speed and gas are decoded; fuel has no channel; delta is timing.
        assert!(v.missing().is_empty());
        let un: Vec<&Source> = v.unresolved();
        assert_eq!(un.len(), 2);
        assert!(un.contains(&&com(CommonChannel::Fuel)));
        assert!(un.contains(&&Source::Timing(TimingValue::Delta)));
        assert_eq!(v.leaf_count(), 3);
    }

    #[test]
    fn a_column_of_the_wrong_length_is_rejected() {
        let mut v = RecordingValues::new(vec![0.0, 1.0]);
        assert!(!v.insert_column("x".into(), vec![1.0]));
        assert!(v.insert_column("x".into(), vec![1.0, 2.0]));
    }

    #[test]
    fn an_empty_recording_has_no_values() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = RecordingValues::new(Vec::new());
        v.set_widget(&w, &|_| None);
        v.set_cursor(1.0);
        assert_eq!(v.span(), (0.0, 0.0));
        assert_eq!(v.get(&com(CommonChannel::Speed)), None);
        assert!(
            v.history(&com(CommonChannel::Speed))
                .iter()
                .all(|x| x.is_nan())
        );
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
