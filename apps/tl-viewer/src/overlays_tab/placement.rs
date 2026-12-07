//! "Position and look" of the Overlays tab: widget, monitor, position,
//! size and opacity of the selected widget.

use eframe::egui;
use tl_settings::overlay_config::{OPACITY_RANGE, OverlaysSection, SCALE_RANGE, WidgetId};
use tl_win::overlay::Monitor;

use super::OverlaysTab;
use super::list::{DELTA_NAME, short_name, widget_name};
use crate::ui_common::form_grid;

impl OverlaysTab {
    /// Widget, monitor, position, size and opacity of the selected widget.
    pub(super) fn placement(&mut self, ui: &mut egui::Ui, o: &mut OverlaysSection) {
        form_grid("overlay_look", crate::settings::LABEL_WIDTH).show(ui, |ui| {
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
}
