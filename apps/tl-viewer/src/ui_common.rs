//! Small pieces shared by the viewer's windows.

use eframe::egui::{self, Color32};

/// Colour of an error line.
pub(crate) const ERROR: Color32 = Color32::from_rgb(0xff, 0x70, 0x70);
/// Colour of a result line.
pub(crate) const OK: Color32 = Color32::LIGHT_GREEN;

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
