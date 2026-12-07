//! The widget list of the Overlays tab: switches, buttons, import and export.

use std::path::Path;

use eframe::egui::{self, RichText};
use tl_settings::overlay_config::{OverlaysSection, WidgetId};
use tl_widgets::{TEMPLATES, Widget, template_widget};

use super::{Action, OverlaysTab};
use crate::theme::{self, icons};
use crate::ui_common::{self, ButtonSize};

/// Longest widget name shown in the list before it is cut.
const NAME_CHARS: usize = 24;
/// Name shown for a widget without a name.
const UNNAMED: &str = "(unnamed)";
/// Name of the built-in widget.
pub(super) const DELTA_NAME: &str = "Time delta";

impl OverlaysTab {
    /// The list of widgets with their switches and buttons, and the buttons
    /// for new, imported and exported widgets.
    pub(super) fn widget_list(
        &mut self,
        ui: &mut egui::Ui,
        o: &mut OverlaysSection,
        settings_path: &Path,
    ) -> Action {
        let mut action = Action::None;
        let mut duplicate = None;
        let mut delete = None;
        let mut export = None;
        ui_common::form_grid("overlay_widgets", 0.0)
            .num_columns(5)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.checkbox(&mut o.delta.enabled, "");
                self.name_cell(ui, WidgetId::Delta, DELTA_NAME);
                ui.label("built-in");
                ui_common::games_menu(ui, &mut o.delta.games, "");
                ui.label("");
                ui.end_row();

                for w in &mut o.widgets {
                    let id = w.widget.id;
                    ui.checkbox(&mut w.widget.enabled, "");
                    self.name_cell(ui, WidgetId::Custom(id), &w.widget.name);
                    ui.label("custom");
                    ui_common::games_menu(ui, &mut w.widget.games, "");
                    ui.horizontal(|ui| {
                        if self.confirm_delete == Some(id) {
                            match ui_common::confirm_inline(
                                ui,
                                "Delete?",
                                "Yes",
                                "No",
                                ButtonSize::Row,
                            ) {
                                Some(true) => delete = Some(id),
                                Some(false) => self.confirm_delete = None,
                                None => {}
                            }
                        } else {
                            let row = |button: ui_common::AppButton| button.size(ButtonSize::Row);
                            if ui
                                .add(row(ui_common::icon_text_button(icons::EDIT, "Edit...")))
                                .clicked()
                            {
                                action = Action::OpenEditor(Some(id));
                            }
                            if ui
                                .add(row(ui_common::icon_text_button(
                                    icons::DUPLICATE,
                                    "Duplicate",
                                )))
                                .clicked()
                            {
                                duplicate = Some(id);
                            }
                            if ui
                                .add(row(ui_common::icon_text_button(icons::EXPORT, "Export...")))
                                .clicked()
                            {
                                export = Some(id);
                            }
                            if ui
                                .add(row(
                                    ui_common::icon_text_button(icons::DELETE, "Delete").danger()
                                ))
                                .clicked()
                            {
                                self.confirm_delete = Some(id);
                            }
                        }
                    });
                    ui.end_row();
                }
            });

        if let Some(id) = duplicate
            && let Some(new) = o.duplicate_widget(id)
        {
            self.selected = WidgetId::Custom(new);
        }
        if let Some(id) = delete {
            o.delete_widget(id);
            self.confirm_delete = None;
        }
        if let Some(id) = export {
            self.export_widget(o, id);
        }

        ui.horizontal(|ui| {
            ui.menu_button(format!("{} New widget...", icons::ADD), |ui| {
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
            if ui.button(format!("{} Import...", icons::IMPORT)).clicked() {
                self.import_widget(o, settings_path);
            }
        });
        if let Some(msg) = &self.message {
            ui.label(RichText::new(msg.as_str()).small().color(theme::ERROR));
        }
        ui.label(
            RichText::new(
                "Shown while driving, over the game in windowed or borderless mode (not in \
             exclusive fullscreen). Started by the logger; nothing is injected into the game.",
            )
            .small()
            .color(theme::TEXT_MUTED),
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
        let id = o.add_widget(w, o.next_free_widget_id(settings_path));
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
}

/// Name of a widget for lists (cut when long, a placeholder when empty).
pub(super) fn short_name(name: &str) -> String {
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
pub(super) fn widget_name(o: &OverlaysSection, id: WidgetId) -> String {
    match id {
        WidgetId::Delta => DELTA_NAME.into(),
        WidgetId::Custom(n) => o
            .widget(n)
            .map_or_else(|| UNNAMED.into(), |w| short_name(&w.widget.name)),
    }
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

#[cfg(test)]
mod tests {
    use super::super::test_util::section;
    use super::*;

    #[test]
    fn names_are_cut_and_games_listed() {
        assert_eq!(short_name("  "), UNNAMED);
        assert_eq!(short_name("Pedals"), "Pedals");
        let long = "x".repeat(40);
        assert_eq!(short_name(&long).chars().count(), NAME_CHARS);
        assert_eq!(crate::ui_common::games_text(&[]), "all games");
        assert_eq!(
            crate::ui_common::games_text(&["acr".into(), "lmu".into()]),
            "ACR, LMU"
        );
    }

    #[test]
    fn export_then_import_gives_the_same_widget_with_a_new_id() {
        let mut original = template_widget(&TEMPLATES[0]).unwrap();
        original.id = 4;
        original.games = vec!["acr".into()];
        let text = widget_toml(&original).unwrap();
        let imported = parse_widget(&text).unwrap();
        let mut o = OverlaysSection::default();
        let id = o.add_widget(imported, 1);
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
            .map(|t| o.add_widget(template_widget(t).unwrap(), 1))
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
