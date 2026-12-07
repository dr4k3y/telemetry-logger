//! Small pieces shared by the viewer's windows.

use eframe::egui;

/// Colours of an error line and a result line.
pub(crate) use crate::theme::{ERROR, OK};

/// One row of a two-column form grid: the label, the control, `end_row`.
pub(crate) fn row<R>(
    ui: &mut egui::Ui,
    label: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.label(label);
    let r = add_contents(ui);
    ui.end_row();
    r
}

/// "all games" for an empty list, else the game ids in capitals.
pub(crate) fn games_text(games: &[String]) -> String {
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

/// A line under the buttons: a result, or a problem.
pub(crate) enum Message {
    Info(String),
    Error(String),
}

impl Message {
    /// Show the message in its colour.
    pub(crate) fn show(&self, ui: &mut egui::Ui) {
        match self {
            Self::Info(t) => ui.colored_label(OK, t),
            Self::Error(t) => ui.colored_label(ERROR, t),
        };
    }
}
