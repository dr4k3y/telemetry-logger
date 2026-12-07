//! A title bar in the theme for the viewer's windows without the Windows
//! frame (the main window and the overlay editor): the title, drag to move,
//! double click to maximise,
//! the minimise, maximise and close buttons, and resizing at the edges.
//!
//! Without the frame, Windows still draws the window shadow.

use eframe::egui::{
    self, Align, Align2, CursorIcon, Layout, Pos2, Rect, ResizeDirection, Sense, TextStyle,
    ViewportCommand,
};

use crate::theme::{self, icons};
use crate::ui_common::icon_button;

/// Height of the title bar.
const HEIGHT: f32 = 32.0;
/// Width of the band along the window edge that resizes the window.
const EDGE: f32 = 5.0;

/// Draws the title bar as a top panel of `ui`, the whole window. Call it
/// before the other panels. The close button asks the window to close, so
/// the caller's close handling (unsaved changes) still runs.
pub(crate) fn show(ui: &mut egui::Ui, id_salt: &str, title: &str) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let frame = egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .inner_margin(egui::Margin::symmetric(theme::M as i8, 0));
    egui::Panel::top(id_salt)
        .exact_size(HEIGHT)
        .frame(frame)
        .show(ui, |ui| {
            let rect = ui.max_rect();
            // Below the buttons: they are added later, so they get the pointer.
            let bar = ui.interact(rect, drag_id(id_salt), Sense::click_and_drag());
            if bar.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if bar.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                title,
                TextStyle::Body.resolve(ui.style()),
                ui.visuals().strong_text_color(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(icon_button(icons::CLOSE, "Close")).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                let (icon, tip) = if maximized {
                    (icons::RESTORE, "Restore")
                } else {
                    (icons::MAXIMISE, "Maximise")
                };
                if ui.add(icon_button(icon, tip)).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                }
                if ui.add(icon_button(icons::MINIMISE, "Minimise")).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            });
        });
}

/// Id of the drag area of the title bar `id_salt`.
fn drag_id(id_salt: &str) -> egui::Id {
    egui::Id::unique((id_salt, "title_bar_drag"))
}

/// The rect of the whole window and a ui for its content, inset by the
/// resize band (none while maximised). The band is painted like the title
/// bar, so it reads as the window frame, and no widget reaches into it: a
/// press there always resizes, and a button never loses its click to it.
pub(crate) fn content_ui(ui: &mut egui::Ui) -> (Rect, egui::Ui) {
    let window = ui.max_rect();
    let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
    let inset = if maximized { 0.0 } else { EDGE };
    ui.painter()
        .rect_filled(window, 0.0, ui.visuals().window_fill);
    let content = ui.new_child(egui::UiBuilder::new().max_rect(window.shrink(inset)));
    (window, content)
}

/// Resizing at the edges of `window` (the whole window, from
/// [`content_ui`]) and its outline. Call it after the panels, with the
/// window's own ui, so its cursor wins. Does nothing while the window is
/// maximised.
pub(crate) fn edges(ui: &egui::Ui, window: Rect) {
    let ctx = ui.ctx();
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    ui.painter().rect_stroke(
        window,
        0.0,
        ui.visuals().window_stroke,
        egui::StrokeKind::Inside,
    );
    let Some(dir) = ctx.pointer_hover_pos().and_then(|p| edge_at(window, p)) else {
        return;
    };
    ctx.set_cursor_icon(cursor(dir));
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

/// The edge or corner of `window` that `p` is on, if any.
fn edge_at(window: Rect, p: Pos2) -> Option<ResizeDirection> {
    if !window.contains(p) {
        return None;
    }
    let west = p.x - window.left() < EDGE;
    let east = window.right() - p.x < EDGE;
    let north = p.y - window.top() < EDGE;
    let south = window.bottom() - p.y < EDGE;
    use ResizeDirection as D;
    match (north, south, west, east) {
        (true, _, true, _) => Some(D::NorthWest),
        (true, _, _, true) => Some(D::NorthEast),
        (_, true, true, _) => Some(D::SouthWest),
        (_, true, _, true) => Some(D::SouthEast),
        (true, ..) => Some(D::North),
        (_, true, ..) => Some(D::South),
        (_, _, true, _) => Some(D::West),
        (_, _, _, true) => Some(D::East),
        _ => None,
    }
}

/// The resize cursor for `dir`.
fn cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn edges_and_corners_resize() {
        let w = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 80.0));
        assert_eq!(edge_at(w, pos2(1.0, 1.0)), Some(ResizeDirection::NorthWest));
        assert_eq!(
            edge_at(w, pos2(99.0, 1.0)),
            Some(ResizeDirection::NorthEast)
        );
        assert_eq!(
            edge_at(w, pos2(1.0, 79.0)),
            Some(ResizeDirection::SouthWest)
        );
        assert_eq!(
            edge_at(w, pos2(99.0, 79.0)),
            Some(ResizeDirection::SouthEast)
        );
        assert_eq!(edge_at(w, pos2(50.0, 2.0)), Some(ResizeDirection::North));
        assert_eq!(edge_at(w, pos2(50.0, 78.0)), Some(ResizeDirection::South));
        assert_eq!(edge_at(w, pos2(2.0, 40.0)), Some(ResizeDirection::West));
        assert_eq!(edge_at(w, pos2(98.0, 40.0)), Some(ResizeDirection::East));
    }

    #[test]
    fn the_inside_and_the_outside_do_not_resize() {
        let w = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 80.0));
        assert_eq!(edge_at(w, pos2(50.0, 40.0)), None);
        assert_eq!(edge_at(w, pos2(50.0, 10.0)), None);
        assert_eq!(edge_at(w, pos2(-1.0, 40.0)), None);
        assert_eq!(edge_at(w, pos2(50.0, 81.0)), None);
    }
}
