//! The screen thumbnail of the Overlays tab: slots, hit testing, dragging
//! and painting of the widgets.

use std::time::Duration;

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind};
use tl_settings::overlay_config::{
    OverlaysSection, Placement, WidgetId, fractions, place, unit_px,
};
use tl_widgets::delta::{self, DeltaLook, DeltaValues};
use tl_widgets::{DisplayList, DrawOp, EDIT_OUTLINE, SampleValues, Widget, build};

use super::OverlaysTab;
use crate::widget_preview::paint_list;

/// Width of the screen thumbnail.
const THUMB_WIDTH: f32 = 300.0;
/// Seconds between updates of the thumbnail's sample values (10 Hz at most).
const PREVIEW_STEP: f64 = 0.1;

/// A widget being dragged in the thumbnail.
pub(super) struct Drag {
    pub(super) id: WidgetId,
    /// Top-left corner of the widget in monitor pixels when the drag began.
    start: Pos2,
    size: (i32, i32),
    /// Pointer position (thumbnail points) when the drag began.
    origin: Pos2,
}

/// Sample values of one custom widget for the thumbnail.
pub(super) struct Preview {
    widget: Widget,
    values: SampleValues,
    /// The time the values were last moved to.
    last_t: f64,
    /// The list built at `last_t`, with the unit and blink phase it used.
    list: Option<(DisplayList, f32, bool)>,
}

impl Preview {
    pub(super) fn new(widget: &Widget) -> Self {
        Self {
            widget: widget.clone(),
            values: SampleValues::new(widget),
            last_t: f64::NEG_INFINITY,
            list: None,
        }
    }
}

/// Where the thumbnail is: the monitor it shows and its scale.
struct Geometry {
    /// Size of the monitor in pixels, and its DPI.
    size: (i32, i32),
    dpi: u32,
    /// Thumbnail points per monitor pixel.
    k: f32,
    /// The thumbnail on the screen.
    screen: Rect,
}

impl Geometry {
    /// Thumbnail point to monitor pixels.
    fn to_monitor(&self, p: Pos2) -> Pos2 {
        Pos2::new(
            (p.x - self.screen.min.x) / self.k,
            (p.y - self.screen.min.y) / self.k,
        )
    }
}

impl OverlaysTab {
    /// Screen thumbnail with every enabled widget on the monitor of the
    /// selected one. Click a widget to select it; drag it to move it.
    pub(super) fn thumbnail(&mut self, ui: &mut egui::Ui, o: &mut OverlaysSection) {
        let count = self.monitors.len();
        let Some(selected) = o.placement(self.selected) else {
            return;
        };
        let mon = selected.monitor_index(count);
        let Some(m) = self.monitors.get(mon).copied() else {
            ui.weak("No monitor found");
            return;
        };
        let (mw, mh) = (m.rect.width(), m.rect.height());
        let k = THUMB_WIDTH / mw.max(1) as f32;

        ui.vertical(|ui| {
            let thumb = egui::vec2(THUMB_WIDTH, mh as f32 * k);
            let (resp, painter) = ui.allocate_painter(thumb, Sense::click_and_drag());
            let geo = Geometry {
                size: (mw, mh),
                dpi: m.dpi,
                k,
                screen: resp.rect,
            };

            let mut slots = thumb_slots(o, self.selected, mon, count, (mw, mh), m.dpi);
            let moved_placement = self.handle_pointer(ui, &resp, o, &slots, &geo);

            // Paint with the placements of this frame.
            if moved_placement || resp.clicked() || resp.drag_started() {
                // The selection or a placement changed in this frame.
                slots = thumb_slots(o, self.selected, mon, count, (mw, mh), m.dpi);
            }
            self.paint(ui, &painter, o, &slots, &geo);
            self.previews.retain(|id, _| o.widget(*id).is_some());
            resp.on_hover_text("Click a widget to choose it, drag it to move it on this monitor");
            if !is_enabled(o, self.selected) {
                ui.small("The chosen widget is switched off, so it is not drawn.");
            }
        });
    }

    /// Pointer: only a widget under the pointer reacts. Selects, drags and
    /// sets the cursor. Returns whether a placement moved.
    fn handle_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        o: &mut OverlaysSection,
        slots: &[Slot],
        geo: &Geometry,
    ) -> bool {
        let (mw, mh) = geo.size;
        let area = (0, 0, mw, mh);
        let k = geo.k;
        if resp.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = hit(slots, geo.to_monitor(origin))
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
            && let Some(id) = hit(slots, geo.to_monitor(p))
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
                // The placements moved: the caller builds the slots again.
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
            && hit(slots, geo.to_monitor(p)).is_some()
        {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        moved_placement
    }

    /// Paints the frame and the widgets of `slots`, the selected one with
    /// an outline.
    fn paint(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        o: &OverlaysSection,
        slots: &[Slot],
        geo: &Geometry,
    ) {
        let (screen, k) = (geo.screen, geo.k);
        painter.rect_filled(screen, 2.0, Color32::from_gray(30));
        painter.rect_stroke(
            screen,
            2.0,
            Stroke::new(1.0, Color32::from_gray(90)),
            StrokeKind::Inside,
        );
        let now = ui.input(|i| i.time);
        let mut animated = false;
        for slot in slots {
            let origin = screen.min + slot.rect.min.to_vec2() * k;
            let delta_list;
            let list = match slot.id {
                WidgetId::Delta => {
                    let unit = o.delta.unit_px(geo.dpi);
                    delta_list = delta_thumbnail(&o.delta.look(), unit);
                    &delta_list
                }
                WidgetId::Custom(n) => {
                    let Some(cfg) = o.widget(n) else { continue };
                    animated = true;
                    let unit = unit_px(cfg.placement.scale, geo.dpi);
                    self.custom_list(now, &cfg.widget, unit)
                }
            };
            paint_list(painter, origin, k, list);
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
        (p.monitor_index(count) == mon).then(|| {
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

/// How the time delta looks in the thumbnail: what the overlay draws for
/// `look` (`unit` pixels per design unit) with the sample values, in its
/// real size, with the overlay's rounded corners.
fn delta_thumbnail(look: &DeltaLook, unit: f32) -> DisplayList {
    let frame = delta::frame(&DeltaValues::SAMPLE, look, unit, false);
    let mut list = DisplayList::default();
    delta::display_list_into(&frame, &mut list);
    // The overlay rounds the corners of its window; the thumbnail rounds
    // the background instead.
    if let Some(DrawOp::Rect { radius, .. }) = list.ops.first_mut() {
        *radius = delta::corner_px(&frame) as f32;
    }
    list
}

#[cfg(test)]
mod tests {
    use super::super::test_util::section;
    use super::*;
    use tl_settings::overlay_config::DeltaOverlay;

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
        let r = slots[1].rect;
        assert_eq!(
            (r.width().round() as i32, r.height().round() as i32),
            (w, h)
        );
        // The other monitor.
        let on_second = thumb_slots(&o, WidgetId::Delta, 1, 2, (1920, 1080), 96);
        assert_eq!(on_second.len(), 1);
        assert_eq!(on_second[0].id, WidgetId::Custom(3));
    }

    #[test]
    fn widget_on_a_disconnected_monitor_is_shown_on_the_first() {
        let mut o = section(&[1]);
        o.widgets[0].placement.monitor = 5;
        assert_eq!(
            thumb_slots(&o, WidgetId::Delta, 0, 1, (800, 600), 96).len(),
            1
        );
    }

    #[test]
    fn delta_thumbnail_has_its_real_size() {
        let o = DeltaOverlay::default();
        for dpi in [96, 144, 192] {
            let list = delta_thumbnail(&o.look(), o.unit_px(dpi));
            assert_eq!((list.width, list.height), o.size_px(dpi), "dpi {dpi}");
        }
        let list = delta_thumbnail(&o.look(), 1.0);
        assert!(
            list.ops
                .iter()
                .any(|op| matches!(op, DrawOp::Text { text, .. } if text == "\u{2212}0.42"))
        );
        // The background is rounded as the overlay's window is.
        assert!(matches!(
            list.ops.first(),
            Some(DrawOp::Rect { radius, .. }) if *radius == 8.0
        ));
    }
}
