//! The canvas: the widget drawn with sample values at a zoom, with a grid,
//! selection outline and handles; click selects, drag moves or resizes.

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use tl_widgets::{DisplayList, EDIT_OUTLINE, URect, Values, Widget, build_into};

use super::geometry::{GRID_STEP, Handle, Point, handle_at, hit_test, move_rect, resize_rect};
use crate::theme::{CANVAS_BG, CANVAS_GRID};
use crate::ui_common::segmented;
use crate::widget_preview::paint_list;

/// Empty room around the widget, in points.
const MARGIN: f32 = 24.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 8.0;
/// Size of a resize handle on screen, in points.
const HANDLE: f32 = 7.0;
/// How far from a handle a press still grabs it, in points.
const HANDLE_REACH: f32 = 6.0;
/// Grid lines closer than this on screen (points) are not drawn.
const MIN_GRID_GAP: f32 = 6.0;
/// Shift lights at their flash level blink this many times a second.
const FLASH_HZ: f64 = 4.0;

const SELECTED: Color32 = Color32::from_rgb(EDIT_OUTLINE.0, EDIT_OUTLINE.1, EDIT_OUTLINE.2);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zoom {
    /// As large as fits the canvas.
    Fit,
    /// Points per design unit.
    Fixed(f32),
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Move,
    Resize(Handle),
}

/// An element being moved or resized.
#[derive(Debug, Clone, Copy)]
struct Drag {
    index: usize,
    action: Action,
    /// The element's rect when the drag started.
    start: URect,
    /// Where the drag started, in design units.
    origin: Point,
}

pub struct Canvas {
    zoom: Zoom,
    grid: bool,
    drag: Option<Drag>,
    /// Display list reused between frames.
    list: DisplayList,
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            zoom: Zoom::Fit,
            grid: true,
            drag: None,
            list: DisplayList::default(),
        }
    }

    /// Whether an element is being moved or resized.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Stop moving or resizing (the element list changed under it).
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    /// Zoom buttons and the grid switch.
    pub fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Zoom");
            segmented(ui, &mut self.zoom, |s| {
                s.option(Zoom::Fit, "Fit");
                s.option(Zoom::Fixed(1.0), "100 %");
                s.option(Zoom::Fixed(2.0), "200 %");
            });
            if let Zoom::Fixed(z) = self.zoom
                && z != 1.0
                && z != 2.0
            {
                ui.weak(format!("{:.0} %", z * 100.0));
            }
            ui.separator();
            ui.checkbox(&mut self.grid, "Grid");
            ui.weak("Ctrl + wheel zooms; Shift while dragging turns snapping off; arrows move by 1 (Shift: 10).");
        });
    }

    /// The canvas in the rest of `ui`. `t` is the sample time in seconds.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut Widget,
        selected: &mut Option<usize>,
        values: &dyn Values,
        t: f64,
    ) {
        let size = Vec2::new(w.size.w.max(1.0), w.size.h.max(1.0));
        let room = ui.available_size() - Vec2::splat(2.0 * MARGIN);
        let scale = match self.zoom {
            Zoom::Fit => (room.x / size.x).min(room.y / size.y),
            Zoom::Fixed(z) => z,
        }
        .clamp(MIN_ZOOM, MAX_ZOOM);
        let content = size * scale + Vec2::splat(2.0 * MARGIN);
        egui::ScrollArea::both()
            .auto_shrink(false)
            .id_salt("oe_canvas")
            .show(ui, |ui| {
                let area = content.max(ui.available_size());
                let (resp, painter) = ui.allocate_painter(area, Sense::click_and_drag());
                let r = resp.rect;
                let origin = Pos2::new(
                    r.min.x + ((area.x - size.x * scale) / 2.0).max(MARGIN),
                    r.min.y + ((area.y - size.y * scale) / 2.0).max(MARGIN),
                );
                if resp.hovered() {
                    let zd = ui.input(|i| i.zoom_delta());
                    if zd != 1.0 {
                        self.zoom = Zoom::Fixed((scale * zd).clamp(MIN_ZOOM, MAX_ZOOM));
                    }
                }
                let view = View { origin, scale };
                self.interact(ui, &resp, view, w, selected);
                painter.rect_filled(r, 0.0, CANVAS_BG);
                let widget_rect = view.rect(URect {
                    x: 0.0,
                    y: 0.0,
                    w: w.size.w,
                    h: w.size.h,
                });
                painter.rect_filled(widget_rect, 0.0, Color32::from_gray(64));
                let phase = (t * FLASH_HZ * 2.0).floor() as i64 % 2 == 0;
                build_into(w, values, scale, false, phase, &mut self.list);
                paint_list(&painter, origin, 1.0, &self.list);
                if self.grid {
                    grid(&painter, view, widget_rect, w);
                }
                self.outlines(&painter, view, w, *selected);
                painter.rect_stroke(
                    widget_rect,
                    0.0,
                    Stroke::new(1.0, Color32::from_gray(140)),
                    StrokeKind::Outside,
                );
            });
    }

    /// Selection, moving and resizing.
    fn interact(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        view: View,
        w: &mut Widget,
        selected: &mut Option<usize>,
    ) {
        let rects: Vec<URect> = w.elements.iter().map(|e| e.rect).collect();
        let reach = HANDLE_REACH / view.scale;
        let handle_under = |p: Point, sel: Option<usize>| {
            sel.and_then(|i| rects.get(i).and_then(|&r| handle_at(r, p, reach)))
        };
        if resp.is_pointer_button_down_on() {
            // Arrow keys and Delete go to the canvas, not to a text field.
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        if resp.drag_started()
            && let Some(p) = ui
                .input(|i| i.pointer.press_origin())
                .map(|p| view.units(p))
        {
            self.drag = match (handle_under(p, *selected), *selected) {
                (Some(h), Some(i)) => Some(Drag {
                    index: i,
                    action: Action::Resize(h),
                    start: rects[i],
                    origin: p,
                }),
                _ => {
                    let hit = hit_test(&rects, p);
                    *selected = hit;
                    hit.map(|i| Drag {
                        index: i,
                        action: Action::Move,
                        start: rects[i],
                        origin: p,
                    })
                }
            };
        }
        if let Some(d) = self.drag
            && resp.dragged()
            && let Some(p) = resp.interact_pointer_pos().map(|p| view.units(p))
            && d.index < w.elements.len()
        {
            let snap = !ui.input(|i| i.modifiers.shift);
            let others: Vec<URect> = rects
                .iter()
                .enumerate()
                .filter(|&(k, _)| k != d.index)
                .map(|(_, r)| *r)
                .collect();
            let delta = (p.0 - d.origin.0, p.1 - d.origin.1);
            w.elements[d.index].rect = match d.action {
                Action::Move => move_rect(d.start, delta, &others, w.size, snap),
                Action::Resize(h) => resize_rect(d.start, h, delta, &others, w.size, snap),
            };
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            self.drag = None;
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos().map(|p| view.units(p))
        {
            *selected = hit_test(&rects, p);
        }

        // Mouse cursor.
        let icon = match self.drag {
            Some(Drag {
                action: Action::Resize(h),
                ..
            }) => Some(resize_icon(h)),
            Some(_) => Some(CursorIcon::Grabbing),
            None => resp.hover_pos().map(|p| view.units(p)).and_then(|p| {
                handle_under(p, *selected)
                    .map(resize_icon)
                    .or_else(|| hit_test(&rects, p).map(|_| CursorIcon::Grab))
            }),
        };
        if let Some(icon) = icon {
            ui.ctx().set_cursor_icon(icon);
        }
    }

    /// Thin frames around all elements; the selected one stronger, with its
    /// handles.
    fn outlines(&self, painter: &egui::Painter, view: View, w: &Widget, selected: Option<usize>) {
        for (i, e) in w.elements.iter().enumerate() {
            if Some(i) != selected {
                painter.rect_stroke(
                    view.rect(e.rect),
                    0.0,
                    Stroke::new(1.0, Color32::from_white_alpha(50)),
                    StrokeKind::Outside,
                );
            }
        }
        let Some(e) = selected.and_then(|i| w.elements.get(i)) else {
            return;
        };
        painter.rect_stroke(
            view.rect(e.rect),
            0.0,
            Stroke::new(1.5, SELECTED),
            StrokeKind::Outside,
        );
        for h in Handle::ALL {
            let (x, y) = h.point(e.rect);
            let c = view.point((x, y));
            let r = Rect::from_center_size(c, Vec2::splat(HANDLE));
            painter.rect_filled(r, 1.0, SELECTED);
            painter.rect_stroke(r, 1.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
        }
    }
}

/// Grid lines every [`GRID_STEP`] units, or every 10 units when those
/// would be too dense.
fn grid(painter: &egui::Painter, view: View, widget_rect: Rect, w: &Widget) {
    let step = [GRID_STEP, 10.0]
        .into_iter()
        .find(|s| s * view.scale >= MIN_GRID_GAP);
    let Some(step) = step else { return };
    let stroke = Stroke::new(1.0, CANVAS_GRID);
    let painter = painter.with_clip_rect(widget_rect.intersect(painter.clip_rect()));
    let mut x = step;
    while x < w.size.w {
        painter.vline(view.point((x, 0.0)).x, widget_rect.y_range(), stroke);
        x += step;
    }
    let mut y = step;
    while y < w.size.h {
        painter.hline(widget_rect.x_range(), view.point((0.0, y)).y, stroke);
        y += step;
    }
}

fn resize_icon(h: Handle) -> CursorIcon {
    match h {
        Handle::NW | Handle::SE => CursorIcon::ResizeNwSe,
        Handle::NE | Handle::SW => CursorIcon::ResizeNeSw,
        Handle::N | Handle::S => CursorIcon::ResizeVertical,
        Handle::E | Handle::W => CursorIcon::ResizeHorizontal,
    }
}

/// Where the widget is on screen and how large.
#[derive(Debug, Clone, Copy)]
struct View {
    origin: Pos2,
    /// Points per design unit.
    scale: f32,
}

impl View {
    fn units(self, p: Pos2) -> Point {
        (
            (p.x - self.origin.x) / self.scale,
            (p.y - self.origin.y) / self.scale,
        )
    }

    fn point(self, p: Point) -> Pos2 {
        self.origin + Vec2::new(p.0, p.1) * self.scale
    }

    fn rect(self, r: URect) -> Rect {
        Rect::from_min_size(self.point((r.x, r.y)), Vec2::new(r.w, r.h) * self.scale)
    }
}
