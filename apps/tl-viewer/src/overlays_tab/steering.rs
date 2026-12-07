//! "Steering lock per car" table of the Overlays tab.

use eframe::egui;
use tl_analysis::CommonChannel;
use tl_games::Game;
use tl_settings::overlay_config::{STEERING_LOCK_RANGE, SteeringLock};

use super::OverlaysTab;
use crate::theme::icons;
use crate::ui_common::{self, ButtonSize};

impl OverlaysTab {
    /// The per-car steering lock table.
    pub(super) fn steering_locks(&self, ui: &mut egui::Ui, locks: &mut Vec<SteeringLock>) {
        ui.label(format!(
            "Used when the game does not publish the steering lock ({}). The car name must match the game's name for it, as stored in recordings.",
            lock_game_names(),
        ));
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
                if ui
                    .add(
                        ui_common::icon_text_button(icons::DELETE, "Delete")
                            .danger()
                            .size(ButtonSize::Row),
                    )
                    .clicked()
                {
                    delete = Some(i);
                }
            });
        }
        if let Some(i) = delete {
            locks.remove(i);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(ui_common::icon_text_button(icons::ADD, "Add").size(ButtonSize::Row))
                .clicked()
            {
                let game = lock_games()
                    .next()
                    .map_or_else(String::new, |g| g.id.to_string());
                locks.push(SteeringLock {
                    game,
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
}

/// The games that publish no steering lock, so the table fills it in.
fn lock_games() -> impl Iterator<Item = &'static Game> {
    tl_games::GAMES.iter().filter(|g| {
        g.decoder
            .common_channel(CommonChannel::SteeringLock)
            .is_none()
    })
}

/// Names of the games in [`lock_games`], joined for the help text.
fn lock_game_names() -> String {
    lock_games().map(|g| g.name).collect::<Vec<_>>().join(", ")
}
