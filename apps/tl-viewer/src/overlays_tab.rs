//! "Overlays" tab of the settings window: the in-game overlays.
//!
//! The overlays are drawn by a separate program (`tl-overlay`) started by
//! the logger. This tab lists the widgets (the built-in time delta and the
//! custom ones), edits where and how they are shown, and can show them on
//! the screen for dragging into place or for testing. Custom widgets
//! themselves are edited in the overlay editor window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use tl_settings::Config;
use tl_settings::overlay_config::{
    BAR_RANGE_S, CustomWidgetConfig, DeltaOverlay, OPACITY_RANGE, OverlaysSection, Placement,
    ReferenceMode, SCALE_RANGE, STEERING_LOCK_RANGE, SteeringLock, WidgetId, delta_layout,
    fractions, place, unit_px,
};
use tl_widgets::{
    Align, DisplayList, DrawOp, EDIT_OUTLINE, PxRect, Rgba, SampleValues, TEMPLATES, Widget, build,
    template_widget,
};
use tl_win::overlay::{Monitor, monitors};

use crate::settings::form_grid;
use crate::widget_preview::paint_list;

/// How often the position is read back from the settings file while the
/// overlay is being dragged into place.
const EDIT_RELOAD: Duration = Duration::from_millis(500);
/// Width of the screen thumbnail.
const THUMB_WIDTH: f32 = 300.0;
/// Seconds between updates of the thumbnail's sample values (10 Hz at most).
const PREVIEW_STEP: f64 = 0.1;
/// Longest widget name shown in the list before it is cut.
const NAME_CHARS: usize = 24;
/// How far a duplicated widget is moved, as a fraction of the room left.
const DUPLICATE_NUDGE: f64 = 0.05;
/// Name shown for a widget without a name.
const UNNAMED: &str = "(unnamed)";
/// Name of the built-in widget.
const DELTA_NAME: &str = "Time delta";

/// What the tab asks the settings window to do.
pub enum Action {
    None,
    /// Save, then show the overlay with sample values.
    SaveAndPreview,
    /// Start or stop dragging the overlay into place.
    ToggleEdit,
    /// Open the overlay editor on the custom widget with this id, or on a
    /// new widget (`None`).
    OpenEditor(Option<u32>),
}

/// A widget being dragged in the thumbnail.
struct Drag {
    id: WidgetId,
    /// Top-left corner of the widget in monitor pixels when the drag began.
    start: Pos2,
    size: (i32, i32),
    /// Pointer position (thumbnail points) when the drag began.
    origin: Pos2,
}

/// Sample values of one custom widget for the thumbnail.
struct Preview {
    widget: Widget,
    values: SampleValues,
    /// The time the values were last moved to.
    last_t: f64,
    /// The list built at `last_t`, with the unit and blink phase it used.
    list: Option<(DisplayList, f32, bool)>,
}

impl Preview {
    fn new(widget: &Widget) -> Self {
        Self {
            widget: widget.clone(),
            values: SampleValues::new(widget),
            last_t: f64::NEG_INFINITY,
            list: None,
        }
    }
}

pub struct OverlaysTab {
    /// Description of the chosen reference recording (loaded in the background).
    file_info: Option<(PathBuf, String)>,
    file_rx: Option<(PathBuf, Receiver<String>)>,
    /// When the overlay's edit mode was started, and the last reload.
    editing: Option<Instant>,
    monitors: Vec<Monitor>,
    /// The widget "Position and look" works on.
    selected: WidgetId,
    /// The custom widget whose delete button waits for confirmation.
    confirm_delete: Option<u32>,
    /// The widget being dragged in the thumbnail.
    drag: Option<Drag>,
    /// Sample values of the custom widgets shown in the thumbnail.
    previews: HashMap<u32, Preview>,
    /// Error of the last export or import, shown under the widget list.
    message: Option<String>,
    /// `(game id, car)` of the recordings open in the viewer, offered as
    /// car names in "Steering lock per car".
    open_cars: Vec<(String, String)>,
}

impl OverlaysTab {
    pub fn new() -> Self {
        Self {
            file_info: None,
            file_rx: None,
            editing: None,
            monitors: Vec::new(),
            selected: WidgetId::Delta,
            confirm_delete: None,
            drag: None,
            previews: HashMap::new(),
            message: None,
            open_cars: Vec::new(),
        }
    }

    /// The `(game id, car)` pairs of the open recordings (empty names are
    /// skipped, duplicates dropped).
    pub fn set_open_cars(&mut self, cars: impl IntoIterator<Item = (String, String)>) {
        let mut out: Vec<(String, String)> = Vec::new();
        for (g, c) in cars {
            if !c.trim().is_empty() && !out.contains(&(g.clone(), c.clone())) {
                out.push((g, c));
            }
        }
        self.open_cars = out;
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
        o: &mut OverlaysSection,
        settings_path: &Path,
        recordings_dir: &Path,
    ) -> Action {
        self.follow_edit(ui.ctx(), o, settings_path);
        self.keep_selection_valid(o);

        ui.heading("Widgets");
        let mut action = self.widget_list(ui, o, settings_path);

        ui.add_space(6.0);
        ui.label(RichText::new("Position and look").strong());
        self.placement(ui, o);
        let buttons = self.buttons(ui);
        if matches!(action, Action::None) {
            action = buttons;
        }

        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new("Time delta options").strong())
            .default_open(false)
            .show(ui, |ui| {
                self.reference(ui, &mut o.delta, recordings_dir);
                Self::show_options(ui, &mut o.delta);
            });
        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new("Steering lock per car").strong())
            .default_open(false)
            .show(ui, |ui| self.steering_locks(ui, &mut o.steering_locks));
        action
    }

    /// The per-car steering lock table.
    fn steering_locks(&self, ui: &mut egui::Ui, locks: &mut Vec<SteeringLock>) {
        ui.label(
            "Used when the game does not publish the steering lock (Assetto Corsa Rally). The car name must match the game's name for it, as stored in recordings.",
        );
        let mut delete = None;
        for (i, l) in locks.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let name = tl_games::get(&l.game).map_or(l.game.as_str(), |g| g.name);
                egui::ComboBox::from_id_salt(("lock_game", i))
                    .selected_text(name)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for g in tl_games::GAMES {
                            ui.selectable_value(&mut l.game, g.id.to_string(), g.name);
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut l.car)
                        .hint_text("car name")
                        .desired_width(150.0),
                );
                ui.add(
                    egui::DragValue::new(&mut l.degrees)
                        .range(STEERING_LOCK_RANGE)
                        .suffix("°"),
                );
                if ui.button("Delete").clicked() {
                    delete = Some(i);
                }
            });
        }
        if let Some(i) = delete {
            locks.remove(i);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add").clicked() {
                locks.push(SteeringLock {
                    game: "acr".to_string(),
                    ..SteeringLock::default()
                });
            }
            for (game, car) in &self.open_cars {
                let known = locks
                    .iter()
                    .any(|l| l.game == *game && l.car.trim().eq_ignore_ascii_case(car.trim()));
                if !known
                    && ui
                        .button(format!("Add open recording's car: {car}"))
                        .clicked()
                {
                    locks.push(SteeringLock {
                        game: game.clone(),
                        car: car.clone(),
                        ..SteeringLock::default()
                    });
                }
            }
        });
    }

    /// The selection, a pending delete and a drag follow widgets that no
    /// longer exist.
    fn keep_selection_valid(&mut self, o: &OverlaysSection) {
        if o.placement(self.selected).is_none() {
            self.selected = WidgetId::Delta;
        }
        if let Some(n) = self.confirm_delete
            && o.widget(n).is_none()
        {
            self.confirm_delete = None;
        }
        if let Some(d) = &self.drag
            && o.placement(d.id).is_none()
        {
            self.drag = None;
        }
    }

    /// The list of widgets with their switches and buttons, and the buttons
    /// for new, imported and exported widgets.
    fn widget_list(
        &mut self,
        ui: &mut egui::Ui,
        o: &mut OverlaysSection,
        settings_path: &Path,
    ) -> Action {
        let mut action = Action::None;
        let mut duplicate = None;
        let mut delete = None;
        let mut export = None;
        egui::Grid::new("overlay_widgets")
            .num_columns(5)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.checkbox(&mut o.delta.enabled, "");
                self.name_cell(ui, WidgetId::Delta, DELTA_NAME);
                ui.label("built-in");
                ui.label("all games");
                ui.label("");
                ui.end_row();

                for w in &mut o.widgets {
                    let id = w.widget.id;
                    ui.checkbox(&mut w.widget.enabled, "");
                    self.name_cell(ui, WidgetId::Custom(id), &w.widget.name);
                    ui.label("custom");
                    ui.label(games_text(&w.widget.games));
                    ui.horizontal(|ui| {
                        if self.confirm_delete == Some(id) {
                            ui.label("Delete?");
                            if ui.small_button("Yes").clicked() {
                                delete = Some(id);
                            }
                            if ui.small_button("No").clicked() {
                                self.confirm_delete = None;
                            }
                        } else {
                            if ui.small_button("Edit...").clicked() {
                                action = Action::OpenEditor(Some(id));
                            }
                            if ui.small_button("Duplicate").clicked() {
                                duplicate = Some(id);
                            }
                            if ui.small_button("Export...").clicked() {
                                export = Some(id);
                            }
                            if ui.small_button("Delete").clicked() {
                                self.confirm_delete = Some(id);
                            }
                        }
                    });
                    ui.end_row();
                }
            });

        if let Some(id) = duplicate
            && let Some(new) = duplicate_widget(o, id)
        {
            self.selected = WidgetId::Custom(new);
        }
        if let Some(id) = delete {
            delete_widget(o, id);
            self.confirm_delete = None;
        }
        if let Some(id) = export {
            self.export_widget(o, id);
        }

        ui.horizontal(|ui| {
            ui.menu_button("New widget...", |ui| {
                if ui.button("Empty widget").clicked() {
                    action = Action::OpenEditor(None);
                    ui.close();
                }
                ui.separator();
                for t in TEMPLATES {
                    if ui.button(t.name).clicked() {
                        match template_widget(t) {
                            Ok(w) => {
                                let id = self.insert_widget(o, w, settings_path);
                                action = Action::OpenEditor(Some(id));
                            }
                            Err(e) => self.message = Some(e),
                        }
                        ui.close();
                    }
                }
            });
            if ui.button("Import...").clicked() {
                self.import_widget(o, settings_path);
            }
        });
        if let Some(msg) = &self.message {
            ui.label(
                RichText::new(msg.as_str())
                    .small()
                    .color(Color32::from_rgb(0xff, 0x60, 0x60)),
            );
        }
        ui.small(
            "Shown while driving, over the game in windowed or borderless mode (not in \
             exclusive fullscreen). Started by the logger; nothing is injected into the game.",
        );
        action
    }

    /// Saves widget `id` as a `.toml` file (the widget only, not its place).
    fn export_widget(&mut self, o: &OverlaysSection, id: u32) {
        let Some(c) = o.widget(id) else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export widget")
            .add_filter("Overlay widget", &["toml"])
            .set_file_name(export_file_name(&c.widget.name))
            .save_file()
        else {
            return;
        };
        self.message = widget_toml(&c.widget)
            .and_then(|text| {
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
            })
            .err();
    }

    /// Reads a widget from a `.toml` file and adds it as a new widget.
    fn import_widget(&mut self, o: &mut OverlaysSection, settings_path: &Path) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import widget")
            .add_filter("Overlay widget", &["toml"])
            .pick_file()
        else {
            return;
        };
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse_widget(&text));
        match parsed {
            Ok(w) => {
                self.insert_widget(o, w, settings_path);
            }
            Err(e) => self.message = Some(format!("{}: {e}", path.display())),
        }
    }

    /// Adds a widget to the draft with a new id and selects it in
    /// "Position and look". The id is free in the draft and in the settings
    /// file, so the editor never takes a number in use.
    fn insert_widget(&mut self, o: &mut OverlaysSection, w: Widget, settings_path: &Path) -> u32 {
        let in_file = Config::load(settings_path)
            .map(|c| c.overlays.next_widget_id())
            .unwrap_or(1);
        let id = add_widget(o, w, in_file);
        self.selected = WidgetId::Custom(id);
        self.message = None;
        id
    }

    /// The name of a widget; clicking it selects the widget.
    fn name_cell(&mut self, ui: &mut egui::Ui, id: WidgetId, name: &str) {
        if ui
            .selectable_label(self.selected == id, short_name(name))
            .on_hover_text("Choose this widget in \"Position and look\"")
            .clicked()
        {
            self.selected = id;
        }
    }

    /// Which recording the delta is compared with.
    fn reference(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay, recordings_dir: &Path) {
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

    /// Widget, monitor, position, size and opacity of the selected widget.
    fn placement(&mut self, ui: &mut egui::Ui, o: &mut OverlaysSection) {
        form_grid("overlay_look").show(ui, |ui| {
            ui.label("Widget");
            let mut selected = self.selected;
            egui::ComboBox::from_id_salt("overlay_widget")
                .selected_text(widget_name(o, selected))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, WidgetId::Delta, DELTA_NAME);
                    for w in &o.widgets {
                        let id = WidgetId::Custom(w.widget.id);
                        ui.selectable_value(&mut selected, id, short_name(&w.widget.name));
                    }
                });
            self.selected = selected;
            ui.end_row();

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
            if let Some(p) = o.placement_mut(self.selected) {
                let current = self
                    .monitors
                    .get(p.monitor)
                    .map_or(format!("{} (not connected)", p.monitor + 1), |m| {
                        label(p.monitor, m)
                    });
                egui::ComboBox::from_id_salt("overlay_monitor")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (i, m) in self.monitors.iter().enumerate() {
                            ui.selectable_value(&mut p.monitor, i, label(i, m));
                        }
                    });
            }
            ui.end_row();

            ui.label("Position");
            if let Some(p) = o.placement_mut(self.selected) {
                ui.horizontal(|ui| {
                    let mut x = p.x * 100.0;
                    let mut y = p.y * 100.0;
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
                    p.x = x / 100.0;
                    p.y = y / 100.0;
                });
            }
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
                    if ui.small_button(text).clicked()
                        && let Some(p) = o.placement_mut(self.selected)
                    {
                        p.x = x;
                        p.y = y;
                    }
                }
            });
            ui.end_row();

            ui.label("");
            self.thumbnail(ui, o);
            ui.end_row();

            ui.label("Size");
            if let Some(p) = o.placement_mut(self.selected) {
                ui.add(
                    egui::Slider::new(&mut p.scale, SCALE_RANGE)
                        .step_by(0.05)
                        .suffix("x"),
                );
            }
            ui.end_row();

            ui.label("Opacity");
            if let Some(opacity) = o.opacity_mut(self.selected) {
                let mut pct = *opacity * 100.0;
                ui.add(
                    egui::Slider::new(
                        &mut pct,
                        OPACITY_RANGE.start() * 100.0..=OPACITY_RANGE.end() * 100.0,
                    )
                    .suffix(" %"),
                );
                *opacity = pct / 100.0;
            }
            ui.end_row();
        });
    }

    /// Buttons to place the overlays on screen and to test them.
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
                    "Shows every enabled widget with a frame: drag each one anywhere on any \
                     monitor, Ctrl + mouse wheel changes the size of the one under the mouse, \
                     Enter or this button ends. The positions are saved at once.",
                )
                .clicked()
            {
                action = Action::ToggleEdit;
            }
            if ui
                .button("Save and show test overlay")
                .on_hover_text(
                    "Saves the settings and shows the overlays with sample values for 10 s",
                )
                .clicked()
            {
                action = Action::SaveAndPreview;
            }
        });
        action
    }

    /// While the overlays are dragged into place, they save their
    /// positions: read them back, so Save does not overwrite them with old
    /// values.
    fn follow_edit(&mut self, ctx: &egui::Context, o: &mut OverlaysSection, path: &Path) {
        let Some(last) = self.editing else { return };
        ctx.request_repaint_after(EDIT_RELOAD);
        if last.elapsed() < EDIT_RELOAD {
            return;
        }
        self.editing = Some(Instant::now());
        if let Ok(c) = Config::load(path) {
            apply_saved_placements(o, &c.overlays);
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

    /// Screen thumbnail with every enabled widget on the monitor of the
    /// selected one. Click a widget to select it; drag it to move it.
    fn thumbnail(&mut self, ui: &mut egui::Ui, o: &mut OverlaysSection) {
        let count = self.monitors.len();
        let Some(selected) = o.placement(self.selected) else {
            return;
        };
        let mon = effective_monitor(selected.monitor, count);
        let Some(m) = self.monitors.get(mon).copied() else {
            ui.weak("No monitor found");
            return;
        };
        let (mw, mh) = (m.rect.width(), m.rect.height());
        let area = (0, 0, mw, mh);
        let k = THUMB_WIDTH / mw.max(1) as f32;

        ui.vertical(|ui| {
            let thumb = egui::vec2(THUMB_WIDTH, mh as f32 * k);
            let (resp, painter) = ui.allocate_painter(thumb, Sense::click_and_drag());
            let screen = resp.rect;
            let to_monitor =
                |p: Pos2| Pos2::new((p.x - screen.min.x) / k, (p.y - screen.min.y) / k);

            // Pointer: only a widget under the pointer reacts.
            let mut slots = thumb_slots(o, self.selected, mon, count, (mw, mh), m.dpi);
            if resp.drag_started()
                && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = hit(&slots, to_monitor(origin))
                    .and_then(|id| slots.iter().find(|s| s.id == id))
                    .map(|s| Drag {
                        id: s.id,
                        start: s.rect.min,
                        size: (s.rect.width() as i32, s.rect.height() as i32),
                        origin,
                    });
                if let Some(d) = &self.drag {
                    self.selected = d.id;
                }
            }
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
                && let Some(id) = hit(&slots, to_monitor(p))
            {
                self.selected = id;
            }
            let mut moved_placement = false;
            if resp.dragged()
                && let Some(d) = &self.drag
                && let Some(now) = resp.interact_pointer_pos()
            {
                let moved = (now - d.origin) / k;
                let pos = (
                    (d.start.x + moved.x).round() as i32,
                    (d.start.y + moved.y).round() as i32,
                );
                let (fx, fy) = fractions(area, d.size, pos);
                if let Some(p) = o.placement_mut(d.id) {
                    p.x = fx;
                    p.y = fy;
                    // The placements moved: the slots are built again below.
                    moved_placement = true;
                }
            }
            if resp.drag_stopped() {
                self.drag = None;
            }
            // The cursor shows what a drag would do.
            if self.drag.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if let Some(p) = resp.hover_pos()
                && hit(&slots, to_monitor(p)).is_some()
            {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }

            // Paint with the placements of this frame.
            if moved_placement || resp.clicked() || resp.drag_started() {
                // The selection or a placement changed in this frame.
                slots = thumb_slots(o, self.selected, mon, count, (mw, mh), m.dpi);
            }
            painter.rect_filled(screen, 2.0, Color32::from_gray(30));
            painter.rect_stroke(
                screen,
                2.0,
                Stroke::new(1.0, Color32::from_gray(90)),
                StrokeKind::Inside,
            );
            let now = ui.input(|i| i.time);
            let mut animated = false;
            for slot in &slots {
                let origin = screen.min + slot.rect.min.to_vec2() * k;
                let delta_list;
                let list = match slot.id {
                    WidgetId::Delta => {
                        let unit = o.delta.unit_px(m.dpi);
                        delta_list = delta_sample_list(slot.size_px(), unit);
                        &delta_list
                    }
                    WidgetId::Custom(n) => {
                        let Some(cfg) = o.widget(n) else { continue };
                        animated = true;
                        let unit = unit_px(cfg.placement.scale, m.dpi);
                        self.custom_list(now, &cfg.widget, unit)
                    }
                };
                paint_list(&painter, origin, k, list);
                if slot.id == self.selected {
                    let r = Rect::from_min_size(origin, slot.rect.size() * k);
                    painter.rect_stroke(
                        r,
                        2.0,
                        Stroke::new(
                            1.5,
                            Color32::from_rgb(EDIT_OUTLINE.0, EDIT_OUTLINE.1, EDIT_OUTLINE.2),
                        ),
                        StrokeKind::Outside,
                    );
                }
            }
            if animated {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(PREVIEW_STEP));
            }
            self.previews.retain(|id, _| o.widget(*id).is_some());
            resp.on_hover_text("Click a widget to choose it, drag it to move it on this monitor");
            if !is_enabled(o, self.selected) {
                ui.small("The chosen widget is switched off, so it is not drawn.");
            }
        });
    }

    /// The display list of a custom widget with sample values at `now`.
    /// The list is rebuilt only when the sample time moved, or the unit or
    /// the blink phase changed.
    fn custom_list(&mut self, now: f64, widget: &Widget, unit: f32) -> &DisplayList {
        let p = self
            .previews
            .entry(widget.id)
            .or_insert_with(|| Preview::new(widget));
        if p.widget != *widget {
            *p = Preview::new(widget);
        }
        let moved = now - p.last_t >= PREVIEW_STEP;
        if moved {
            p.values.set_time(now);
            p.last_t = now;
        }
        let phase = (now * 3.0) as i64 % 2 == 0;
        let fresh = matches!(&p.list, Some((_, u, ph)) if *u == unit && *ph == phase);
        if moved || !fresh {
            p.list = Some((build(&p.widget, &p.values, unit, false, phase), unit, phase));
        }
        match &p.list {
            Some((list, ..)) => list,
            None => unreachable!("the list was built above"),
        }
    }
}

/// A widget in the thumbnail: where it is on the monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    id: WidgetId,
    /// Rectangle in pixels of the monitor.
    rect: Rect,
}

impl Slot {
    fn size_px(&self) -> (i32, i32) {
        (
            self.rect.width().round() as i32,
            self.rect.height().round() as i32,
        )
    }
}

/// The monitor a widget is shown on: its own if it is connected, else the
/// first (what the overlay does).
fn effective_monitor(index: usize, count: usize) -> usize {
    if index < count { index } else { 0 }
}

/// Whether the widget exists and is switched on.
fn is_enabled(o: &OverlaysSection, id: WidgetId) -> bool {
    match id {
        WidgetId::Delta => o.delta.enabled,
        WidgetId::Custom(n) => o.widget(n).is_some_and(|w| w.widget.enabled),
    }
}

/// The enabled widgets shown on monitor `mon` (of `count`, `size` pixels at
/// `dpi`), in drawing order: the selected one last, so it is on top.
fn thumb_slots(
    o: &OverlaysSection,
    selected: WidgetId,
    mon: usize,
    count: usize,
    size: (i32, i32),
    dpi: u32,
) -> Vec<Slot> {
    let area = (0, 0, size.0, size.1);
    let slot = |id: WidgetId, p: Placement, px: (i32, i32)| {
        (effective_monitor(p.monitor, count) == mon).then(|| {
            let (x, y) = place(area, px, p.x, p.y);
            Slot {
                id,
                rect: Rect::from_min_size(
                    Pos2::new(x as f32, y as f32),
                    egui::vec2(px.0 as f32, px.1 as f32),
                ),
            }
        })
    };
    let delta = o
        .delta
        .enabled
        .then(|| slot(WidgetId::Delta, o.delta.placement, o.delta.size_px(dpi)))
        .flatten();
    let custom = o
        .widgets
        .iter()
        .filter(|w| w.widget.enabled)
        .filter_map(|w| slot(WidgetId::Custom(w.widget.id), w.placement, w.size_px(dpi)));
    let mut slots: Vec<Slot> = delta.into_iter().chain(custom).collect();
    // Stable: the others keep their order.
    slots.sort_by_key(|s| s.id == selected);
    slots
}

/// The widget at `pos` (monitor pixels): the one drawn last wins.
fn hit(slots: &[Slot], pos: Pos2) -> Option<WidgetId> {
    slots
        .iter()
        .rev()
        .find(|s| s.rect.contains(pos))
        .map(|s| s.id)
}

/// How the time delta looks in the thumbnail: a dark rounded box of its
/// real size `size` (pixels, `unit` pixels per design unit) with a sample
/// delta. A shared display list of the delta could move to `tl-widgets`.
fn delta_sample_list(size: (i32, i32), unit: f32) -> DisplayList {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let pad = delta_layout::PAD * unit;
    DisplayList {
        width: size.0,
        height: size.1,
        ops: vec![
            DrawOp::Rect {
                r: PxRect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h,
                },
                color: Rgba(0x14, 0x16, 0x1a, 0xff),
                radius: 6.0 * unit,
            },
            DrawOp::Text {
                r: PxRect {
                    x: pad,
                    y: pad,
                    w: (w - 2.0 * pad).max(0.0),
                    h: delta_layout::MAIN_H * unit,
                },
                text: "+0.42".into(),
                px: 40.0 * unit,
                bold: true,
                color: Rgba(0xf0, 0xf0, 0xf0, 0xff),
                align: Align::Center,
            },
        ],
    }
}

/// Name of a widget for lists (cut when long, a placeholder when empty).
fn short_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return UNNAMED.into();
    }
    if name.chars().count() <= NAME_CHARS {
        return name.into();
    }
    let cut: String = name.chars().take(NAME_CHARS - 1).collect();
    format!("{cut}\u{2026}")
}

/// Name of a widget.
fn widget_name(o: &OverlaysSection, id: WidgetId) -> String {
    match id {
        WidgetId::Delta => DELTA_NAME.into(),
        WidgetId::Custom(n) => o
            .widget(n)
            .map_or_else(|| UNNAMED.into(), |w| short_name(&w.widget.name)),
    }
}

/// "all games", or the game ids.
fn games_text(games: &[String]) -> String {
    if games.is_empty() {
        "all games".into()
    } else {
        games
            .iter()
            .map(|g| g.to_uppercase())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Adds a copy of the custom widget `id` right after it, with a new id, the
/// name plus " (copy)" and a position moved a little so it does not hide
/// the original. Returns the new id.
fn duplicate_widget(o: &mut OverlaysSection, id: u32) -> Option<u32> {
    let index = o.widgets.iter().position(|w| w.widget.id == id)?;
    let new_id = o.next_widget_id();
    let mut copy = o.widgets[index].clone();
    copy.widget.id = new_id;
    copy.widget.name = format!("{} (copy)", copy.widget.name.trim());
    let nudge = |v: f64| {
        if v + DUPLICATE_NUDGE <= 1.0 {
            v + DUPLICATE_NUDGE
        } else {
            (v - DUPLICATE_NUDGE).max(0.0)
        }
    };
    copy.placement.x = nudge(copy.placement.x);
    copy.placement.y = nudge(copy.placement.y);
    o.widgets.insert(index + 1, copy);
    Some(new_id)
}

/// Removes the custom widget `id`. Returns whether it existed.
fn delete_widget(o: &mut OverlaysSection, id: u32) -> bool {
    let before = o.widgets.len();
    o.widgets.retain(|w| w.widget.id != id);
    o.widgets.len() != before
}

/// Adds `widget` as a new custom widget: enabled, with the default place and
/// opacity. Its id is the next free one, but at least `min_id`. Returns it.
fn add_widget(o: &mut OverlaysSection, mut widget: Widget, min_id: u32) -> u32 {
    let id = o.next_widget_id().max(min_id);
    widget.id = id;
    widget.enabled = true;
    o.widgets.push(CustomWidgetConfig {
        widget,
        ..CustomWidgetConfig::default()
    });
    id
}

/// The widget as TOML text, the format of an exported file.
fn widget_toml(w: &Widget) -> Result<String, String> {
    toml::to_string_pretty(w).map_err(|e| e.to_string())
}

/// Parses an exported (or hand-written) widget.
fn parse_widget(text: &str) -> Result<Widget, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// A file name for an exported widget: its name without characters that
/// Windows does not allow in file names.
fn export_file_name(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        "widget.toml".into()
    } else {
        format!("{clean}.toml")
    }
}

/// Takes the placements of `saved` (read from the settings file while the
/// overlays were dragged into place) into `draft`, matching widgets by id.
/// Everything else in the draft stays as it is; widgets that are not in
/// `saved` keep their placement.
fn apply_saved_placements(draft: &mut OverlaysSection, saved: &OverlaysSection) {
    draft.delta.placement = saved.delta.placement;
    for w in &mut draft.widgets {
        if let Some(s) = saved.widget(w.widget.id) {
            w.placement = s.placement;
        }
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

/// The reference file must exist when it is chosen, and the computed
/// channels of every custom widget must be valid.
pub fn validate(o: &OverlaysSection) -> Result<(), String> {
    let d = &o.delta;
    if d.reference == ReferenceMode::File {
        match &d.reference_file {
            None => return Err("Choose a recording as the reference (Overlays).".into()),
            Some(p) if !p.is_file() => {
                return Err(format!("Reference recording not found: {}", p.display()));
            }
            _ => {}
        }
    }
    if o.steering_locks.iter().any(|l| l.car.trim().is_empty()) {
        return Err("A steering lock row has no car name (Overlays).".into());
    }
    for w in &o.widgets {
        let (_, errors) = w.widget.compile();
        if let Some(e) = errors.first() {
            return Err(format!(
                "Widget \"{}\", computed channel {e} (Overlays).",
                short_name(&w.widget.name)
            ));
        }
    }
    Ok(())
}

/// Default settings of the tab (the others are kept): the time delta
/// settings are reset. The custom widgets are kept, since resetting them
/// would delete work the user built in the editor.
pub fn defaults(c: &mut Config) {
    c.overlays.delta = DeltaOverlay::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_widgets::Computed;

    fn custom(id: u32, name: &str) -> CustomWidgetConfig {
        let mut c = CustomWidgetConfig::default();
        c.widget.id = id;
        c.widget.name = name.into();
        c
    }

    fn section(ids: &[u32]) -> OverlaysSection {
        OverlaysSection {
            widgets: ids.iter().map(|&i| custom(i, &format!("W{i}"))).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn topmost_widget_is_hit() {
        let r = |x: f32, y: f32| Rect::from_min_size(Pos2::new(x, y), egui::vec2(100.0, 50.0));
        let slots = [
            Slot {
                id: WidgetId::Delta,
                rect: r(0.0, 0.0),
            },
            Slot {
                id: WidgetId::Custom(1),
                rect: r(50.0, 20.0),
            },
        ];
        // Only the first one.
        assert_eq!(hit(&slots, Pos2::new(10.0, 10.0)), Some(WidgetId::Delta));
        // Overlap: the one drawn last wins.
        assert_eq!(
            hit(&slots, Pos2::new(60.0, 30.0)),
            Some(WidgetId::Custom(1))
        );
        // Only the second one, and nothing.
        assert_eq!(
            hit(&slots, Pos2::new(140.0, 60.0)),
            Some(WidgetId::Custom(1))
        );
        assert_eq!(hit(&slots, Pos2::new(300.0, 300.0)), None);
        assert_eq!(hit(&[], Pos2::new(1.0, 1.0)), None);
    }

    #[test]
    fn slots_cover_enabled_widgets_on_the_monitor_with_the_selected_on_top() {
        let mut o = section(&[1, 2, 3]);
        o.delta.enabled = true;
        o.widgets[1].widget.enabled = false;
        o.widgets[2].placement.monitor = 1;
        let slots = thumb_slots(&o, WidgetId::Delta, 0, 2, (1920, 1080), 96);
        let ids: Vec<_> = slots.iter().map(|s| s.id).collect();
        // Widget 2 is off, widget 3 is on the other monitor, the selected
        // delta is drawn last.
        assert_eq!(ids, [WidgetId::Custom(1), WidgetId::Delta]);
        // Real size at 96 DPI and scale 1.
        let (w, h) = o.delta.size_px(96);
        assert_eq!(slots[1].size_px(), (w, h));
        // The other monitor.
        let on_second = thumb_slots(&o, WidgetId::Delta, 1, 2, (1920, 1080), 96);
        assert_eq!(on_second.len(), 1);
        assert_eq!(on_second[0].id, WidgetId::Custom(3));
    }

    #[test]
    fn disconnected_monitor_falls_back_to_the_first() {
        assert_eq!(effective_monitor(0, 2), 0);
        assert_eq!(effective_monitor(1, 2), 1);
        assert_eq!(effective_monitor(2, 2), 0);
        let mut o = section(&[1]);
        o.widgets[0].placement.monitor = 5;
        assert_eq!(
            thumb_slots(&o, WidgetId::Delta, 0, 1, (800, 600), 96).len(),
            1
        );
    }

    #[test]
    fn duplicate_gets_a_new_id_name_and_place() {
        let mut o = section(&[1, 4]);
        o.widgets[0].placement.x = 0.5;
        o.widgets[0].placement.y = 1.0;
        let new = duplicate_widget(&mut o, 1).unwrap();
        assert_eq!(new, 5);
        // Right after the original.
        let ids: Vec<u32> = o.widgets.iter().map(|w| w.widget.id).collect();
        assert_eq!(ids, [1, 5, 4]);
        let copy = o.widget(5).unwrap();
        assert_eq!(copy.widget.name, "W1 (copy)");
        assert!((copy.placement.x - 0.55).abs() < 1e-9);
        // At the far edge it moves back, not out.
        assert!((copy.placement.y - 0.95).abs() < 1e-9);
        // The original is untouched; a second copy gets yet another id.
        assert_eq!(o.widget(1).unwrap().placement.x, 0.5);
        assert_eq!(duplicate_widget(&mut o, 1), Some(6));
        assert_eq!(duplicate_widget(&mut o, 99), None);
    }

    #[test]
    fn delete_removes_only_that_widget() {
        let mut o = section(&[1, 2]);
        assert!(delete_widget(&mut o, 1));
        assert!(!delete_widget(&mut o, 1));
        assert_eq!(o.widgets.len(), 1);
        assert_eq!(o.widgets[0].widget.id, 2);
    }

    #[test]
    fn saved_placements_are_applied_by_id() {
        let mut draft = section(&[1, 2, 7]);
        draft.widgets[0].widget.name = "draft name".into();
        draft.widgets[0].opacity = 0.3;
        let mut saved = section(&[2, 1]);
        saved.delta.placement.x = 0.9;
        saved.widgets[0].placement.x = 0.1;
        saved.widgets[1].placement.y = 0.7;
        saved.widgets[1].widget.name = "saved name".into();
        apply_saved_placements(&mut draft, &saved);
        assert_eq!(draft.delta.placement.x, 0.9);
        assert_eq!(draft.widget(2).unwrap().placement.x, 0.1);
        assert_eq!(draft.widget(1).unwrap().placement.y, 0.7);
        // Nothing but placements is taken; unknown widgets stay as they are.
        assert_eq!(draft.widget(1).unwrap().widget.name, "draft name");
        assert_eq!(draft.widget(1).unwrap().opacity, 0.3);
        assert_eq!(draft.widget(7).unwrap().placement, Placement::default());
    }

    #[test]
    fn validate_names_the_widget_and_channel() {
        let mut o = section(&[1, 2]);
        assert!(validate(&o).is_ok());
        o.widgets[1].widget.computed.push(Computed {
            name: "boost".into(),
            formula: "speed *".into(),
        });
        let e = validate(&o).unwrap_err();
        assert!(e.contains("W2"), "{e}");
        assert!(e.contains("boost"), "{e}");
        // A valid formula passes.
        o.widgets[1].widget.computed[0].formula = "speed * 2".into();
        assert!(validate(&o).is_ok());
    }

    #[test]
    fn validate_rejects_a_lock_row_without_a_car() {
        let mut o = section(&[]);
        o.steering_locks.push(SteeringLock::default());
        assert!(validate(&o).is_err());
        o.steering_locks[0].car = "SkodaFabiaRSRally2".into();
        assert!(validate(&o).is_ok());
    }

    #[test]
    fn validate_still_checks_the_reference_file() {
        let mut o = section(&[]);
        o.delta.reference = ReferenceMode::File;
        assert!(validate(&o).is_err());
    }

    #[test]
    fn defaults_reset_the_delta_and_keep_the_widgets() {
        let mut c = Config {
            overlays: section(&[1, 2]),
            ..Config::default()
        };
        c.overlays.delta.enabled = true;
        c.overlays.delta.show_bar = false;
        defaults(&mut c);
        assert_eq!(c.overlays.delta, DeltaOverlay::default());
        assert_eq!(c.overlays.widgets.len(), 2);
    }

    #[test]
    fn names_are_cut_and_games_listed() {
        assert_eq!(short_name("  "), UNNAMED);
        assert_eq!(short_name("Pedals"), "Pedals");
        let long = "x".repeat(40);
        assert_eq!(short_name(&long).chars().count(), NAME_CHARS);
        assert_eq!(games_text(&[]), "all games");
        assert_eq!(games_text(&["acr".into(), "lmu".into()]), "ACR, LMU");
    }

    #[test]
    fn delta_sample_has_its_real_size() {
        let list = delta_sample_list((250, 80), 1.0);
        assert_eq!((list.width, list.height), (250, 80));
        assert!(
            list.ops
                .iter()
                .any(|op| matches!(op, DrawOp::Text { text, .. } if text == "+0.42"))
        );
    }

    #[test]
    fn imported_widget_gets_a_fresh_id_and_keeps_its_name() {
        let mut o = section(&[1, 5]);
        let mut w = template_widget(&TEMPLATES[1]).unwrap();
        w.id = 1;
        w.enabled = false;
        let id = add_widget(&mut o, w, 2);
        assert_eq!(id, 6);
        let added = o.widget(6).unwrap();
        assert_eq!(added.widget.name, "Pedals");
        assert!(added.widget.enabled);
        assert_eq!(added.placement, Placement::default());
        assert_eq!(added.opacity, CustomWidgetConfig::default().opacity);
        // The id from the settings file wins when it is higher.
        let w = template_widget(&TEMPLATES[0]).unwrap();
        assert_eq!(add_widget(&mut o, w, 9), 9);
    }

    #[test]
    fn export_then_import_gives_the_same_widget_with_a_new_id() {
        let mut original = template_widget(&TEMPLATES[0]).unwrap();
        original.id = 4;
        original.games = vec!["acr".into()];
        let text = widget_toml(&original).unwrap();
        let imported = parse_widget(&text).unwrap();
        let mut o = OverlaysSection::default();
        let id = add_widget(&mut o, imported, 1);
        let mut expected = original.clone();
        expected.id = id;
        expected.enabled = true;
        assert_eq!(o.widget(id).unwrap().widget, expected);
    }

    #[test]
    fn bad_import_text_is_an_error() {
        assert!(parse_widget("name = ").is_err());
        assert!(
            parse_widget(
                "[size]
w = \"wide\""
            )
            .is_err()
        );
    }

    #[test]
    fn templates_added_get_unique_ids() {
        let mut o = section(&[2]);
        let ids: Vec<u32> = TEMPLATES
            .iter()
            .map(|t| add_widget(&mut o, template_widget(t).unwrap(), 1))
            .collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), TEMPLATES.len());
        assert!(ids.iter().all(|&id| id > 2));
        assert_eq!(o.widgets.len(), TEMPLATES.len() + 1);
    }

    #[test]
    fn export_file_names_are_safe() {
        assert_eq!(export_file_name("Pedals"), "Pedals.toml");
        assert_eq!(export_file_name(" a/b:c? "), "a_b_c_.toml");
        assert_eq!(export_file_name("Speed."), "Speed.toml");
        assert_eq!(export_file_name("  "), "widget.toml");
    }
}
