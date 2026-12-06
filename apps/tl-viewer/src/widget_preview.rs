//! Paints widget display lists with egui, for the widget previews in the
//! Overlays tab and the overlay editor. Text uses Segoe UI when it is
//! installed, so previews look like the GDI overlay.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Stroke, Vec2};
use tl_widgets::{Align, DisplayList, DrawOp, PxRect, Rgba};

/// Font family names of the Segoe UI fonts (regular and bold).
const SEGOE: &str = "segoe";
const SEGOE_BOLD: &str = "segoe-bold";
const SEGOE_FILE: &str = r"C:\Windows\Fonts\segoeui.ttf";
const SEGOE_BOLD_FILE: &str = r"C:\Windows\Fonts\segoeuib.ttf";

/// Paints every op of `list` with its top-left corner at `origin`, every
/// coordinate multiplied by `scale`.
pub fn paint_list(painter: &egui::Painter, origin: Pos2, scale: f32, list: &DisplayList) {
    let (segoe, segoe_bold) = segoe_fonts(painter);
    for op in &list.ops {
        match op {
            DrawOp::Rect { r, color, radius } => {
                painter.rect_filled(
                    screen_rect(origin, scale, *r),
                    *radius * scale,
                    colour(*color),
                );
            }
            DrawOp::Text {
                r,
                text,
                px,
                bold,
                color,
                align,
            } => {
                let rect = screen_rect(origin, scale, *r);
                let (pos, anchor) = text_anchor(rect, *align);
                let font = FontId::new(*px * scale, text_family(*bold, segoe, segoe_bold));
                // Text may not spill out of its own rectangle.
                let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
                clipped.text(pos, anchor, text, font, colour(*color));
            }
            DrawOp::Polyline {
                points,
                color,
                width,
            } => {
                let points: Vec<Pos2> = points
                    .iter()
                    .map(|&(x, y)| origin + Vec2::new(x, y) * scale)
                    .collect();
                painter.add(egui::Shape::line(
                    points,
                    Stroke::new(*width * scale, colour(*color)),
                ));
            }
            DrawOp::Circle { c, radius, color } => {
                painter.circle_filled(
                    origin + Vec2::new(c.0, c.1) * scale,
                    *radius * scale,
                    colour(*color),
                );
            }
        }
    }
}

/// Size on screen of `list` at `scale`.
// used by the Overlays tab (T56) and the editor (T57)
#[allow(dead_code)]
pub fn list_size(list: &DisplayList, scale: f32) -> Vec2 {
    Vec2::new(list.width as f32 * scale, list.height as f32 * scale)
}

/// Loads the Segoe UI fonts as the families `"segoe"` and `"segoe-bold"`.
/// Does nothing when either file is missing. The default fonts stay in place.
/// Call once at start-up, never per frame.
pub fn install_segoe_fonts(ctx: &egui::Context) {
    let (Ok(regular), Ok(bold)) = (std::fs::read(SEGOE_FILE), std::fs::read(SEGOE_BOLD_FILE))
    else {
        return;
    };
    ctx.add_font(segoe_insert(SEGOE, regular));
    ctx.add_font(segoe_insert(SEGOE_BOLD, bold));
}

fn segoe_insert(name: &str, bytes: Vec<u8>) -> egui::FontInsert {
    egui::FontInsert::new(
        name,
        egui::FontData::from_owned(bytes),
        vec![egui::InsertFontFamily {
            family: FontFamily::Name(name.into()),
            priority: egui::FontPriority::Highest,
        }],
    )
}

/// Set once both Segoe UI families have been seen. Fonts are installed once at
/// start-up and never removed, so after this the check is skipped. Only the
/// viewer's one egui context paints previews.
static SEGOE_READY: AtomicBool = AtomicBool::new(false);

/// Whether the regular and bold Segoe UI families are installed. Checks the
/// context until both are found, then only reads the flag.
fn segoe_fonts(painter: &egui::Painter) -> (bool, bool) {
    if SEGOE_READY.load(Ordering::Relaxed) {
        return (true, true);
    }
    let segoe = font_loaded(painter, SEGOE);
    let segoe_bold = font_loaded(painter, SEGOE_BOLD);
    if segoe && segoe_bold {
        SEGOE_READY.store(true, Ordering::Relaxed);
    }
    (segoe, segoe_bold)
}

/// Whether the font family `name` has been installed.
fn font_loaded(painter: &egui::Painter, name: &str) -> bool {
    let family = FontFamily::Name(name.into());
    painter.fonts(|f| f.definitions().families.contains_key(&family))
}

/// Font family for a text op. Bold uses the bold Segoe font when loaded,
/// otherwise the proportional font.
fn text_family(bold: bool, segoe: bool, segoe_bold: bool) -> FontFamily {
    match (bold, segoe, segoe_bold) {
        (true, _, true) => FontFamily::Name(SEGOE_BOLD.into()),
        (false, true, _) => FontFamily::Name(SEGOE.into()),
        _ => FontFamily::Proportional,
    }
}

/// Screen rectangle of a widget rectangle drawn at `origin` and `scale`.
fn screen_rect(origin: Pos2, scale: f32, r: PxRect) -> Rect {
    Rect::from_min_size(
        origin + Vec2::new(r.x, r.y) * scale,
        Vec2::new(r.w, r.h) * scale,
    )
}

/// Where text goes inside `rect` for `align`: the anchor point (vertically
/// centred) and the anchor corner of the text.
fn text_anchor(rect: Rect, align: Align) -> (Pos2, Align2) {
    let mid_y = rect.center().y;
    match align {
        Align::Left => (Pos2::new(rect.left(), mid_y), Align2::LEFT_CENTER),
        Align::Center => (rect.center(), Align2::CENTER_CENTER),
        Align::Right => (Pos2::new(rect.right(), mid_y), Align2::RIGHT_CENTER),
    }
}

/// Converts a widget colour to egui's colour type (alpha is not premultiplied).
fn colour(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_keeps_channels_and_alpha() {
        let c = colour(Rgba(10, 20, 30, 128));
        assert_eq!(c, Color32::from_rgba_unmultiplied(10, 20, 30, 128));
        assert_eq!(c.a(), 128);
        assert_eq!(colour(Rgba(255, 255, 255, 255)), Color32::WHITE);
    }

    #[test]
    fn text_anchor_follows_alignment() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 40.0));
        assert_eq!(
            text_anchor(rect, Align::Left),
            (Pos2::new(10.0, 40.0), Align2::LEFT_CENTER)
        );
        assert_eq!(
            text_anchor(rect, Align::Center),
            (Pos2::new(60.0, 40.0), Align2::CENTER_CENTER)
        );
        assert_eq!(
            text_anchor(rect, Align::Right),
            (Pos2::new(110.0, 40.0), Align2::RIGHT_CENTER)
        );
    }

    #[test]
    fn list_size_scales_width_and_height() {
        let list = DisplayList {
            width: 200,
            height: 50,
            ops: Vec::new(),
        };
        assert_eq!(list_size(&list, 1.0), Vec2::new(200.0, 50.0));
        assert_eq!(list_size(&list, 0.5), Vec2::new(100.0, 25.0));
        assert_eq!(list_size(&DisplayList::default(), 2.0), Vec2::ZERO);
    }

    #[test]
    fn text_family_uses_segoe_only_when_loaded() {
        assert_eq!(
            text_family(false, true, false),
            FontFamily::Name(SEGOE.into())
        );
        assert_eq!(text_family(false, false, true), FontFamily::Proportional);
        assert_eq!(
            text_family(true, true, true),
            FontFamily::Name(SEGOE_BOLD.into())
        );
        assert_eq!(text_family(true, true, false), FontFamily::Proportional);
    }
}
