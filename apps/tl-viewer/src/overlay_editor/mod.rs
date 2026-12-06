//! The overlay editor: a separate window (own viewport) for building one
//! custom widget. Left: add elements, the element list and the computed
//! channels. Centre: the canvas. Right: properties of the selected element.
//! Save writes the widget into the settings file and tells the overlay.

mod canvas;
mod computed;
mod geometry;
mod history;
mod model;
mod picker;
mod preview;
mod properties;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, Key, Modifiers, RichText, ViewportBuilder, ViewportCommand, ViewportId,
};
use tl_settings::Config;
use tl_settings::overlay_config::{WIDGET_HZ_RANGE, WIDGET_RADIUS_RANGE, WIDGET_SIZE_RANGE};
use tl_widgets::{CompileError, Rgba, Widget};

use self::canvas::Canvas;
use self::computed::ComputedPanel;
use self::geometry::nudge;
use self::history::History;
use self::model::{
    NewKind, duplicate, merge_widget, new_element, new_widget, normalise, save_problem, summary,
};
use self::picker::Picker;
use self::preview::Preview;

/// Initial size of the editor window, in points.
const WINDOW_SIZE: [f32; 2] = [1200.0, 750.0];
/// Redraw interval of the animated sample values.
const REPAINT: Duration = Duration::from_millis(50);
/// Arrow keys move an element by this many units (Shift: ten times).
const NUDGE: f32 = 1.0;
const ERROR: Color32 = Color32::from_rgb(0xff, 0x70, 0x70);
const OK: Color32 = Color32::LIGHT_GREEN;

/// What to open the editor on.
struct Request {
    path: PathBuf,
    widget: Option<Widget>,
    next_id: u32,
}

/// The editor window. Create it once; [`Self::open`] shows a widget in it.
pub struct OverlayEditor {
    session: Option<Session>,
}

impl OverlayEditor {
    pub fn new() -> Self {
        Self { session: None }
    }

    /// Open on a copy of a widget from the Settings draft (`Some`) or on a
    /// new widget (`None`). `next_id` is a free id for a new widget.
    ///
    /// While the editor holds unsaved changes to another widget, it asks
    /// what to do with them first.
    pub fn open(&mut self, settings_path: &Path, widget: Option<Widget>, next_id: u32) {
        let request = Request {
            path: settings_path.to_path_buf(),
            widget,
            next_id,
        };
        match &mut self.session {
            Some(s) if s.dirty() => {
                s.pending = Some(request);
                s.confirm_close = true;
                s.focus = true;
            }
            _ => self.session = Some(Session::new(request)),
        }
    }

    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// Draws the editor window if it is open. Returns the widget id on the
    /// frame the widget was saved.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<u32> {
        let s = self.session.as_mut()?;
        let builder = ViewportBuilder::default()
            .with_title(s.title())
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size([900.0, 520.0]);
        let id = ViewportId::from_hash_of("overlay_editor");
        let mut saved = None;
        ctx.show_viewport_immediate(id, builder, |ui, _class| {
            saved = s.frame(ui);
        });
        if std::mem::take(&mut s.focus) {
            ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        }
        if s.close {
            let next = s.pending.take();
            self.session = next.map(Session::new);
            ctx.request_repaint();
        }
        saved
    }
}

/// A message under the buttons.
enum Message {
    Info(String),
    Error(String),
}

/// One widget being edited.
struct Session {
    path: PathBuf,
    draft: Widget,
    /// The widget as last saved (or opened); the draft differs when there
    /// are unsaved changes.
    saved: Widget,
    history: History<Widget>,
    selected: Option<usize>,
    canvas: Canvas,
    computed: ComputedPanel,
    picker: Picker,
    preview: Preview,
    errors: Vec<CompileError>,
    start: Instant,
    message: Option<Message>,
    /// The "Save, Discard, Cancel" question is shown.
    confirm_close: bool,
    /// The window is to close after this frame.
    close: bool,
    /// Bring the window to the front after this frame.
    focus: bool,
    /// What to open once this one is closed.
    pending: Option<Request>,
    /// Counts idle frames: changes made during one gesture (typing, a drag)
    /// share a gesture number and become one undo step.
    gesture: u64,
    was_active: bool,
    /// Input arrived in the previous frame, so the draft may still change.
    recent_input: bool,
    /// This frame had input or follows one: the draft is checked for changes.
    checking: bool,
    /// `dirty()` as of the last check, for the top bar.
    unsaved: bool,
    last_key: Option<u64>,
    /// An element was nudged with the arrow keys this frame (its index).
    nudged: Option<usize>,
    /// This frame's change is a step of its own (a button was pressed).
    discrete: bool,
}

impl Session {
    fn new(r: Request) -> Self {
        let mut draft = r.widget.unwrap_or_else(|| Widget {
            id: r.next_id,
            ..new_widget()
        });
        normalise(&mut draft);
        let game = draft.games.first().map_or("", String::as_str).to_string();
        let (_, errors) = draft.compile();
        Self {
            path: r.path,
            saved: draft.clone(),
            history: History::new(draft.clone()),
            selected: None,
            canvas: Canvas::new(),
            computed: ComputedPanel::default(),
            picker: Picker::new(&game),
            preview: Preview::new(&draft),
            errors,
            draft,
            start: Instant::now(),
            message: None,
            confirm_close: false,
            close: false,
            focus: false,
            pending: None,
            gesture: 0,
            was_active: false,
            recent_input: false,
            checking: true,
            unsaved: false,
            last_key: None,
            nudged: None,
            discrete: false,
        }
    }

    fn title(&self) -> String {
        let name = self.draft.name.trim();
        let name = if name.is_empty() { "(unnamed)" } else { name };
        let star = if self.dirty() { " *" } else { "" };
        format!("Overlay editor \u{2014} {name}{star}")
    }

    fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    /// New sample values and compile errors after the draft changed.
    fn rebuild(&mut self) {
        self.preview.rebuild(&self.draft);
        self.errors = self.draft.compile().1;
    }

    /// Show another state of the draft (undo, redo).
    fn jump(&mut self, w: Widget) {
        self.draft = w;
        if self
            .selected
            .is_some_and(|i| i >= self.draft.elements.len())
        {
            self.selected = None;
        }
        self.canvas.cancel();
        self.computed.reset();
        self.rebuild();
    }

    fn undo(&mut self) {
        if let Some(w) = self.history.undo().cloned() {
            self.jump(w);
        }
    }

    fn redo(&mut self) {
        if let Some(w) = self.history.redo().cloned() {
            self.jump(w);
        }
    }

    /// One frame of the window. Returns the widget id when it was saved.
    fn frame(&mut self, ui: &mut egui::Ui) -> Option<u32> {
        let ctx = ui.ctx().clone();
        let mut saved = None;
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.dirty() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.confirm_close = true;
            } else {
                self.close = true;
            }
        }
        // The draft only changes through input, so an idle frame skips the
        // comparisons of the draft with its history and its saved state.
        let busy = ctx.input(|i| {
            !i.events.is_empty()
                || i.pointer.any_down()
                || i.pointer.any_released()
                || i.pointer.delta() != egui::Vec2::ZERO
        });
        self.checking = busy || self.recent_input || self.discrete || self.nudged.is_some();
        self.recent_input = busy;
        if busy {
            // One more frame after the input, to show the result.
            ctx.request_repaint();
        }
        self.tidy();
        self.keys(&ctx);
        let elapsed = self.start.elapsed().as_secs_f64();
        if let Some(game) = self.preview.tick(&ctx, &self.draft, elapsed) {
            self.picker.set_game(&game);
        }

        let mut want_save = false;
        egui::Panel::top("oe_top").show(ui, |ui| {
            want_save = self.top_bar(ui);
        });
        egui::Panel::left("oe_left")
            .resizable(true)
            .default_size(340.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("oe_left_scroll")
                    .show(ui, |ui| self.left(ui));
            });
        egui::Panel::right("oe_right")
            .resizable(true)
            .default_size(330.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("oe_right_scroll")
                    .show(ui, |ui| {
                        properties::show(ui, &mut self.draft, self.selected, &mut self.picker);
                    });
            });
        if self.preview.has_bar() {
            egui::Panel::bottom("oe_preview").show(ui, |ui| self.preview.bar(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.canvas.toolbar(ui);
            let t = self.preview.time();
            self.canvas.show(
                ui,
                &mut self.draft,
                &mut self.selected,
                self.preview.values(),
                t,
            );
        });
        if want_save {
            saved = self.save();
        }
        if self.confirm_close {
            saved = self.confirm(&ctx).or(saved);
        }
        self.record(&ctx);
        if self.checking {
            self.unsaved = self.dirty();
        }
        if self.preview.shows_sample() {
            // The sample values move with time; a recording asks for its own
            // repaints while it plays.
            ctx.request_repaint_after(REPAINT);
        }
        saved
    }

    /// Tidy the draft while nothing is being edited, so lists the user was
    /// editing do not jump around under the pointer. Joins the step that
    /// just ended.
    fn tidy(&mut self) {
        if self.was_active || !self.checking {
            return;
        }
        normalise(&mut self.draft);
        if self.draft != *self.history.current() {
            self.history.record(&self.draft, self.last_key);
            self.rebuild();
        }
    }

    /// Keyboard shortcuts, unless a text field has the keyboard.
    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo) = ctx.input_mut(|i| {
            let redo = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y);
            (!redo && i.consume_key(Modifiers::COMMAND, Key::Z), redo)
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        let Some(i) = self.selected.filter(|&i| i < self.draft.elements.len()) else {
            return;
        };
        if self.canvas.is_dragging() {
            return;
        }
        let (step, delete, keys) = ctx.input(|inp| {
            let step = if inp.modifiers.shift {
                10.0 * NUDGE
            } else {
                NUDGE
            };
            let pressed = |k| inp.key_pressed(k);
            let dx = f32::from(u8::from(pressed(Key::ArrowRight)))
                - f32::from(u8::from(pressed(Key::ArrowLeft)));
            let dy = f32::from(u8::from(pressed(Key::ArrowDown)))
                - f32::from(u8::from(pressed(Key::ArrowUp)));
            (step, pressed(Key::Delete), (dx, dy))
        });
        if delete {
            self.remove_element(i);
        } else if keys != (0.0, 0.0) {
            let e = &mut self.draft.elements[i];
            e.rect = nudge(e.rect, (keys.0 * step, keys.1 * step), self.draft.size);
            self.nudged = Some(i);
        }
    }

    fn remove_element(&mut self, i: usize) {
        if i < self.draft.elements.len() {
            self.draft.elements.remove(i);
            self.selected = None;
            self.canvas.cancel();
            self.discrete = true;
        }
    }

    /// Records the draft as an undo step when it changed.
    fn record(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        let dragged = ctx.dragged_id();
        let active = self.canvas.is_dragging() || focused.is_some() || dragged.is_some();
        let key = if self.discrete {
            None
        } else if let Some(i) = self.nudged {
            Some(hash_of(&("nudge", i)))
        } else if active {
            Some(hash_of(&("gesture", self.gesture, focused, dragged)))
        } else {
            None
        };
        if (self.checking || self.discrete || self.nudged.is_some())
            && self.draft != *self.history.current()
        {
            self.history.record(&self.draft, key);
            self.rebuild();
            self.last_key = key;
        }
        if !active {
            self.gesture += 1;
        }
        self.was_active = active;
        self.nudged = None;
        self.discrete = false;
    }

    /// The rows of widget settings and the buttons. Returns whether Save
    /// was pressed.
    fn top_bar(&mut self, ui: &mut egui::Ui) -> bool {
        let mut save = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut self.draft.name).desired_width(160.0));
            games_menu(ui, &mut self.draft.games);
            let size = &mut self.draft.size;
            ui.label("Size");
            ui.add(
                egui::DragValue::new(&mut size.w)
                    .range(WIDGET_SIZE_RANGE)
                    .speed(1.0)
                    .prefix("w "),
            );
            ui.add(
                egui::DragValue::new(&mut size.h)
                    .range(WIDGET_SIZE_RANGE)
                    .speed(1.0)
                    .prefix("h "),
            );
            ui.label("Background");
            let Rgba(r, g, b, a) = &mut self.draft.background;
            let mut rgb = [*r, *g, *b];
            egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
            [*r, *g, *b] = rgb;
            ui.add(
                egui::DragValue::new(a)
                    .range(0..=255)
                    .prefix("alpha ")
                    .speed(1.0),
            )
            .on_hover_text("0 is clear, 255 is solid");
            ui.label("Radius");
            ui.add(
                egui::DragValue::new(&mut self.draft.radius)
                    .range(WIDGET_RADIUS_RANGE)
                    .speed(0.2),
            );
            ui.label("Redraw");
            ui.add(
                egui::DragValue::new(&mut self.draft.redraw_hz)
                    .range(WIDGET_HZ_RANGE)
                    .suffix(" Hz"),
            )
            .on_hover_text("How often the overlay redraws this widget at most");
            ui.label("Preview game");
            self.picker.game_combo(ui);
            self.preview.source_combo(ui, &self.path, &self.draft);
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
                .on_hover_text("Ctrl+Y")
                .clicked()
            {
                self.redo();
            }
            ui.separator();
            let blocked = save_problem(&self.draft, &self.errors);
            let button = ui.add_enabled(
                blocked.is_none(),
                egui::Button::new(RichText::new("Save").strong()),
            );
            if let Some(p) = &blocked {
                button.on_disabled_hover_text(p);
            } else {
                save = button.clicked();
            }
            if ui.button("Close").clicked() {
                if self.dirty() {
                    self.confirm_close = true;
                } else {
                    self.close = true;
                }
            }
            if self.unsaved {
                ui.weak("unsaved changes");
            }
            if let Some(p) = &blocked {
                ui.colored_label(ERROR, p);
            } else if let Some(m) = &self.message {
                message_label(ui, m);
            }
        });
        save
    }

    /// Add palette, element list and computed channels.
    fn left(&mut self, ui: &mut egui::Ui) {
        ui.heading("Add");
        ui.horizontal_wrapped(|ui| {
            for k in NewKind::ALL {
                if ui.button(k.label()).clicked() {
                    let e = new_element(k, &self.draft);
                    self.draft.elements.push(e);
                    self.selected = Some(self.draft.elements.len() - 1);
                    self.canvas.cancel();
                    self.discrete = true;
                }
            }
        });
        ui.add_space(6.0);
        self.element_list(ui);
        ui.add_space(6.0);
        ui.separator();
        self.computed.show(
            ui,
            &mut self.draft,
            &self.errors,
            self.preview.values(),
            &mut self.picker,
        );
    }

    /// Elements in drawing order (the last is on top).
    fn element_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("Elements");
        if self.draft.elements.is_empty() {
            ui.weak("Add an element above.");
        }
        for (i, e) in self.draft.elements.iter().enumerate() {
            if ui
                .selectable_label(self.selected == Some(i), summary(e))
                .clicked()
            {
                self.selected = Some(i);
            }
        }
        let Some(i) = self.selected.filter(|&i| i < self.draft.elements.len()) else {
            return;
        };
        let last = self.draft.elements.len() - 1;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(i > 0, egui::Button::new("Up"))
                .on_hover_text("Draw earlier (further back)")
                .clicked()
            {
                self.draft.elements.swap(i, i - 1);
                self.selected = Some(i - 1);
                self.discrete = true;
            }
            if ui
                .add_enabled(i < last, egui::Button::new("Down"))
                .on_hover_text("Draw later (further front)")
                .clicked()
            {
                self.draft.elements.swap(i, i + 1);
                self.selected = Some(i + 1);
                self.discrete = true;
            }
            if ui.button("Duplicate").clicked()
                && let Some(copy) = duplicate(&self.draft, i)
            {
                self.draft.elements.insert(i + 1, copy);
                self.selected = Some(i + 1);
                self.discrete = true;
            }
            if ui.button("Delete").on_hover_text("Delete key").clicked() {
                self.remove_element(i);
            }
        });
    }

    /// Save the draft into the settings file and tell the overlay. Returns
    /// the widget id when it was saved.
    fn save(&mut self) -> Option<u32> {
        if let Some(p) = save_problem(&self.draft, &self.errors) {
            self.message = Some(Message::Error(p));
            return None;
        }
        let mut w = self.draft.clone();
        normalise(&mut w);
        let id = match write_widget(&self.path, &w) {
            Ok(id) => id,
            Err(e) => {
                self.message = Some(Message::Error(format!("{e:#}")));
                return None;
            }
        };
        let text = match tl_settings::notify_settings_changed() {
            Ok(_) => "Saved.".to_string(),
            Err(e) => format!("Saved, but the running programs could not be told: {e}"),
        };
        self.message = Some(Message::Info(text));
        self.saved = w;
        self.unsaved = false;
        Some(id)
    }

    /// The question shown when closing with unsaved changes. Returns the
    /// widget id when it was saved.
    fn confirm(&mut self, ctx: &egui::Context) -> Option<u32> {
        let mut saved = None;
        egui::Window::new("Unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let name = self.draft.name.trim();
                ui.label(format!("Save the changes to \"{name}\"?"));
                if let Some(m) = &self.message {
                    message_label(ui, m);
                }
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Save").strong()).clicked() {
                        saved = self.save();
                        if saved.is_some() {
                            self.close = true;
                        }
                    }
                    if ui.button("Discard").clicked() {
                        self.close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_close = false;
                        self.pending = None;
                    }
                });
            });
        saved
    }
}

fn hash_of(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn message_label(ui: &mut egui::Ui, m: &Message) {
    match m {
        Message::Info(t) => ui.colored_label(OK, t),
        Message::Error(t) => ui.colored_label(ERROR, t),
    };
}

/// Which games the widget is shown for.
fn games_menu(ui: &mut egui::Ui, games: &mut Vec<String>) {
    let text = if games.is_empty() {
        "All games".to_string()
    } else {
        games.join(", ").to_uppercase()
    };
    ui.menu_button(format!("Games: {text}"), |ui| {
        if ui.selectable_label(games.is_empty(), "All games").clicked() {
            games.clear();
        }
        for g in tl_games::GAMES {
            let mut on = games.iter().any(|x| x == g.id);
            if ui.checkbox(&mut on, g.name).changed() {
                if on {
                    games.push(g.id.to_string());
                } else {
                    games.retain(|x| x != g.id);
                }
            }
        }
        ui.weak("None ticked: every game");
    });
}

/// Store `widget` in the settings file `path` (see [`merge_widget`]) and
/// return its id. Other settings in the file stay as they are.
fn write_widget(path: &Path, widget: &Widget) -> anyhow::Result<u32> {
    let mut id = widget.id;
    Config::edit(path, |c| id = merge_widget(&mut c.overlays, widget))?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use tl_settings::overlay_config::Placement;

    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tl-editor-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("config.toml")
    }

    #[test]
    fn writing_adds_then_replaces_a_widget_in_the_file() {
        let path = temp_file("write");
        let mut c = Config::default();
        c.overlays.delta.enabled = true;
        c.save(&path).expect("save");

        let mut w = new_widget();
        w.id = 4;
        w.name = "First".into();
        assert_eq!(write_widget(&path, &w).expect("write"), 4);
        // Placement set in the Overlays tab in the meantime.
        Config::edit(&path, |c| {
            c.overlays.widgets[0].placement = Placement {
                x: 0.3,
                ..Placement::default()
            };
            c.overlays.widgets[0].opacity = 0.5;
        })
        .expect("edit");
        w.name = "Second".into();
        assert_eq!(write_widget(&path, &w).expect("write"), 4);

        let c = Config::load(&path).expect("load");
        assert!(c.overlays.delta.enabled, "other settings stay");
        assert_eq!(c.overlays.widgets.len(), 1);
        let stored = &c.overlays.widgets[0];
        assert_eq!(stored.widget.name, "Second");
        assert_eq!(stored.placement.x, 0.3);
        assert_eq!(stored.opacity, 0.5);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    fn session() -> Session {
        let mut w = new_widget();
        w.id = 7;
        Session::new(Request {
            path: PathBuf::from("unused.toml"),
            widget: Some(w),
            next_id: 8,
        })
    }

    #[test]
    fn a_new_widget_gets_the_id_it_was_given() {
        let s = Session::new(Request {
            path: PathBuf::from("unused.toml"),
            widget: None,
            next_id: 12,
        });
        assert_eq!(s.draft.id, 12);
        assert!(!s.dirty(), "an untouched new widget needs no question");
    }

    #[test]
    fn undo_and_redo_restore_the_draft() {
        let mut s = session();
        let before = s.draft.clone();
        s.draft.name = "Changed".into();
        s.history.record(&s.draft, None);
        assert!(s.dirty());
        s.undo();
        assert_eq!(s.draft, before);
        assert!(!s.dirty());
        s.redo();
        assert_eq!(s.draft.name, "Changed");
    }

    #[test]
    fn undo_drops_a_selection_that_no_longer_exists() {
        let mut s = session();
        let e = new_element(NewKind::Label, &s.draft);
        s.draft.elements.push(e);
        s.history.record(&s.draft, None);
        s.selected = Some(0);
        s.undo();
        assert_eq!(s.selected, None);
        assert!(s.draft.elements.is_empty());
    }

    #[test]
    fn removing_an_element_clears_the_selection() {
        let mut s = session();
        let e = new_element(NewKind::Bar, &s.draft);
        s.draft.elements.push(e);
        s.selected = Some(0);
        s.remove_element(0);
        assert!(s.draft.elements.is_empty());
        assert_eq!(s.selected, None);
        // An index past the end changes nothing.
        s.remove_element(3);
    }

    #[test]
    fn the_title_names_the_widget_and_marks_changes() {
        let mut s = session();
        assert!(s.title().ends_with("New widget"), "{}", s.title());
        s.draft.name = String::new();
        assert!(s.title().contains("(unnamed)"));
        assert!(s.title().ends_with('*'));
    }

    #[test]
    fn opening_another_widget_while_unsaved_asks_first() {
        let mut ed = OverlayEditor::new();
        assert!(!ed.is_open());
        ed.open(Path::new("a.toml"), None, 1);
        assert!(ed.is_open());
        // Untouched: replaced at once.
        ed.open(Path::new("a.toml"), None, 2);
        assert_eq!(ed.session.as_ref().map(|s| s.draft.id), Some(2));
        // Edited: kept, with the new request waiting.
        let s = ed.session.as_mut().expect("open");
        s.draft.name = "Edited".into();
        ed.open(Path::new("a.toml"), None, 3);
        let s = ed.session.as_ref().expect("open");
        assert_eq!(s.draft.id, 2);
        assert!(s.confirm_close);
        assert_eq!(s.pending.as_ref().map(|r| r.next_id), Some(3));
    }
}
