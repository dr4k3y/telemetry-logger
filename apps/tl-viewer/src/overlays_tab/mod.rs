//! "Overlays" tab of the settings window: the in-game overlays.
//!
//! The overlays are drawn by a separate program (`tl-overlay`) started by
//! the logger. This tab lists the widgets (the built-in time delta and the
//! custom ones), edits where and how they are shown, and can show them on
//! the screen for dragging into place or for testing. Custom widgets
//! themselves are edited in the overlay editor window.

mod delta;
mod list;
mod placement;
mod steering;
mod thumbnail;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use tl_settings::Config;
use tl_settings::overlay_config::{DeltaOverlay, OverlaysSection, ReferenceMode, WidgetId};
use tl_widgets::EDIT_OUTLINE;
use tl_win::overlay::{Monitor, monitors};

use crate::ui_common;
use list::short_name;
use thumbnail::{Drag, Preview};

/// How often the position is read back from the settings file while the
/// overlay is being dragged into place.
const EDIT_RELOAD: Duration = Duration::from_millis(500);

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

        ui_common::section(ui, "Widgets");
        let mut action = self.widget_list(ui, o, settings_path);

        ui.add_space(6.0);
        ui_common::section(ui, "Position and look");
        self.placement(ui, o);
        let buttons = self.buttons(ui);
        if matches!(action, Action::None) {
            action = buttons;
        }

        ui.add_space(6.0);
        ui_common::collapsing("Time delta options")
            .default_open(false)
            .show(ui, |ui| {
                self.reference(ui, &mut o.delta, recordings_dir);
                Self::show_options(ui, &mut o.delta);
            });
        ui.add_space(6.0);
        ui_common::collapsing("Steering lock per car")
            .default_open(false)
            .show(ui, |ui| self.steering_locks(ui, &mut o.steering_locks));
        action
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

    /// Buttons to place the overlays on screen and to test them.
    fn buttons(&self, ui: &mut egui::Ui) -> Action {
        let mut action = Action::None;
        ui.horizontal(|ui| {
            let text = if self.is_editing() {
                RichText::new("Done positioning").color(Color32::from_rgb(
                    EDIT_OUTLINE.0,
                    EDIT_OUTLINE.1,
                    EDIT_OUTLINE.2,
                ))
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
                .add(ui_common::primary_button("Save and show test overlay"))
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
            o.apply_saved_placements(&c.overlays);
        }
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
mod test_util {
    use super::*;
    use tl_settings::overlay_config::CustomWidgetConfig;

    pub(super) fn custom(id: u32, name: &str) -> CustomWidgetConfig {
        let mut c = CustomWidgetConfig::default();
        c.widget.id = id;
        c.widget.name = name.into();
        c
    }

    pub(super) fn section(ids: &[u32]) -> OverlaysSection {
        OverlaysSection {
            widgets: ids.iter().map(|&i| custom(i, &format!("W{i}"))).collect(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::section;
    use super::*;
    use tl_settings::overlay_config::SteeringLock;
    use tl_widgets::Computed;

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
        c.overlays.delta.look.show_bar = false;
        defaults(&mut c);
        assert_eq!(c.overlays.delta, DeltaOverlay::default());
        assert_eq!(c.overlays.widgets.len(), 2);
    }
}
