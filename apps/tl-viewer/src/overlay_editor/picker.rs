//! Choosing a source: common channels, the widget's computed channels,
//! timing values and the preview game's channels (grouped like the
//! viewer's channel tree, with a filter).

use eframe::egui::{self, PopupCloseBehavior, RichText};
use tl_analysis::{Channel, CommonChannel};
use tl_games::Game;
use tl_widgets::{Source, TimingValue};

use crate::labels::channel_label;
use crate::panels::{alone, group_channels};
use crate::theme::TEXT_MUTED;

/// Height of the list in a picker popup.
const LIST_HEIGHT: f32 = 380.0;

/// Name shown for a timing value.
pub fn timing_label(t: TimingValue) -> &'static str {
    match t {
        TimingValue::Delta => "Delta",
        TimingValue::Predicted => "Predicted time",
        TimingValue::RunTime => "Run time",
        TimingValue::Reference => "Reference time",
    }
}

/// `label [unit]`, or the label alone without a unit.
fn with_unit(label: &str, unit: &str) -> String {
    if unit.is_empty() {
        label.to_string()
    } else {
        format!("{label} [{unit}]")
    }
}

/// How `s` is written in a formula.
pub fn formula_text(s: &Source) -> String {
    match s {
        Source::Common(c) => c.key().to_string(),
        Source::Channel { game, name } => format!("{{{game}:{name}}}"),
        Source::Computed(n) => n.clone(),
        Source::Timing(t) => t.key().to_string(),
    }
}

/// The preview game and its channel list.
pub struct Picker {
    game: Option<&'static Game>,
    catalogue: Vec<Channel>,
    filter: String,
}

impl Picker {
    /// A picker for the game `id` (the first game when unknown).
    pub fn new(id: &str) -> Self {
        let mut p = Self {
            game: None,
            catalogue: Vec::new(),
            filter: String::new(),
        };
        p.set_game(id);
        p
    }

    /// Switch the preview game (the first game when `id` is unknown).
    pub fn set_game(&mut self, id: &str) {
        let game = tl_games::get(id).or_else(|| tl_games::GAMES.first());
        if game.map(|g| g.id) != self.game.map(|g| g.id) {
            self.catalogue = game.map(|g| g.decoder.live_channels()).unwrap_or_default();
            self.game = game;
        }
    }

    /// Combo box choosing the preview game.
    pub fn game_combo(&mut self, ui: &mut egui::Ui) {
        let current = self.game.map_or("", |g| g.name);
        let mut chosen = None;
        egui::ComboBox::from_id_salt("oe_preview_game")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for g in tl_games::GAMES {
                    let on = self.game.is_some_and(|c| c.id == g.id);
                    if ui.selectable_label(on, g.name).clicked() {
                        chosen = Some(g.id);
                    }
                }
            })
            .response
            .on_hover_text("Whose channels the source lists offer");
        if let Some(id) = chosen {
            self.set_game(id);
        }
    }

    /// How `s` is shown on a button.
    pub fn label(&self, s: &Source) -> String {
        match s {
            Source::Common(c) => with_unit(c.label(), c.unit()),
            Source::Channel { game, name } => {
                let unit = self
                    .game
                    .filter(|g| g.id == game)
                    .and_then(|_| self.catalogue.iter().find(|c| &c.name == name))
                    .map_or("", |c| c.unit);
                with_unit(&format!("{}: {name}", game.to_uppercase()), unit)
            }
            Source::Computed(n) => format!("{n} (computed)"),
            Source::Timing(t) => format!("{} (timing)", timing_label(*t)),
        }
    }

    /// A button showing `source` that opens the list; returns whether the
    /// source was changed.
    pub fn source_combo(
        &mut self,
        ui: &mut egui::Ui,
        id_salt: impl std::hash::Hash + std::fmt::Debug,
        source: &mut Source,
        computed: &[String],
    ) -> bool {
        let mut picked = None;
        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(self.label(source))
            .width(200.0)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                picked = self.list(ui, computed, Some(source));
                if picked.is_some() {
                    ui.close();
                }
            });
        match picked {
            Some(p) if p != *source => {
                *source = p;
                true
            }
            _ => false,
        }
    }

    /// A menu button with the list for inserting into a formula; returns the
    /// chosen source.
    pub fn insert_menu(&mut self, ui: &mut egui::Ui, computed: &[String]) -> Option<Source> {
        let config = egui::containers::menu::MenuConfig::new()
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        egui::containers::menu::MenuButton::new("Insert channel...")
            .config(config)
            .ui(ui, |ui| {
                let picked = self.list(ui, computed, None);
                if picked.is_some() {
                    ui.close();
                }
                picked
            })
            .1
            .and_then(|r| r.inner)
    }

    /// The filter and the sections; returns the clicked source.
    fn list(
        &mut self,
        ui: &mut egui::Ui,
        computed: &[String],
        current: Option<&Source>,
    ) -> Option<Source> {
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("filter")
                .desired_width(240.0),
        );
        let filter = self.filter.to_lowercase();
        let matches = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
        let mut picked = None;
        let mut item = |ui: &mut egui::Ui, s: Source, text: String| {
            if ui.selectable_label(current == Some(&s), text).clicked() {
                picked = Some(s);
            }
        };
        egui::ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .id_salt("oe_picker_list")
            .show(ui, |ui| {
                ui.set_min_width(240.0);
                section(ui, "Common");
                for c in CommonChannel::ALL {
                    if matches(c.key()) || matches(c.label()) {
                        item(ui, Source::Common(c), with_unit(c.label(), c.unit()));
                    }
                }
                if !computed.is_empty() {
                    section(ui, "Computed");
                    for n in computed.iter().filter(|n| matches(n)) {
                        item(ui, Source::Computed(n.clone()), n.clone());
                    }
                }
                section(ui, "Timing");
                for t in TimingValue::ALL {
                    if matches(t.key()) || matches(timing_label(t)) {
                        item(ui, Source::Timing(t), timing_label(t).to_string());
                    }
                }
                let Some(game) = self.game else { return };
                section(ui, &format!("{} channels", game.name));
                let channel = |ch: &Channel| Source::Channel {
                    game: game.id.to_string(),
                    name: ch.name.clone(),
                };
                for (group, list) in group_channels(&self.catalogue, &self.filter) {
                    if let &[k] = list.as_slice()
                        && alone(&self.catalogue, k)
                    {
                        let ch = &self.catalogue[k];
                        item(ui, channel(ch), channel_label(ch));
                    } else {
                        egui::CollapsingHeader::new(group)
                            .id_salt(("oe_group", game.id, group))
                            .default_open(!self.filter.is_empty())
                            .show(ui, |ui| {
                                for k in list {
                                    let ch = &self.catalogue[k];
                                    item(ui, channel(ch), channel_label(ch));
                                }
                            });
                    }
                }
            });
        picked
    }
}

/// A group title in the list: strong and muted.
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).strong().color(TEXT_MUTED));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_written_as_formulas() {
        let cases = [
            (Source::Common(CommonChannel::MaxRpm), "max_rpm"),
            (
                Source::Channel {
                    game: "acr".into(),
                    name: "wheel_load FL".into(),
                },
                "{acr:wheel_load FL}",
            ),
            (Source::Computed("balance".into()), "balance"),
            (Source::Timing(TimingValue::RunTime), "run_time"),
        ];
        for (s, text) in cases {
            assert_eq!(formula_text(&s), text);
            // The text parses back to the same source.
            let parsed = tl_widgets::parse_formula(text, &["balance"]).expect(text);
            assert_eq!(parsed, tl_widgets::Expr::Source(s));
        }
    }

    #[test]
    fn unknown_preview_game_falls_back_to_the_first() {
        let p = Picker::new("no such game");
        assert_eq!(p.game.map(|g| g.id), tl_games::GAMES.first().map(|g| g.id));
        assert!(!p.catalogue.is_empty());
    }
}
