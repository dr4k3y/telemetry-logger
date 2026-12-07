//! Paints widget display lists with egui, for the widget previews in the
//! Overlays tab and the overlay editor. Text uses Segoe UI when it is
//! installed, so previews look like the GDI overlay.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Stroke, Vec2};
use tl_widgets::{Align, DisplayList, DrawOp, PxRect, Rgb, Rgba};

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

/// Loads the Segoe UI fonts as the families `"segoe"` and `"segoe-bold"`,
/// and puts regular Segoe UI first in the proportional family, so the whole
/// viewer uses it. Does nothing when either file is missing. The default
/// fonts stay in place as the fallback for glyphs Segoe UI lacks.
/// Call once at start-up, never per frame.
pub fn install_segoe_fonts(ctx: &egui::Context) {
    let (Ok(regular), Ok(bold)) = (std::fs::read(SEGOE_FILE), std::fs::read(SEGOE_BOLD_FILE))
    else {
        return;
    };
    let regular_families = [FontFamily::Proportional, FontFamily::Name(SEGOE.into())];
    ctx.add_font(segoe_insert(SEGOE, regular, &regular_families));
    let bold_families = [FontFamily::Name(SEGOE_BOLD.into())];
    ctx.add_font(segoe_insert(SEGOE_BOLD, bold, &bold_families));
}

/// The font `name`, placed first in each of `families`.
fn segoe_insert(name: &str, bytes: Vec<u8>, families: &[FontFamily]) -> egui::FontInsert {
    egui::FontInsert::new(
        name,
        egui::FontData::from_owned(bytes),
        families
            .iter()
            .map(|family| egui::InsertFontFamily {
                family: family.clone(),
                priority: egui::FontPriority::Highest,
            })
            .collect(),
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

/// Converts a palette colour to egui's colour type (opaque). It is `const`
/// so the viewer's colour constants can be built from `tl_widgets::palette`.
pub(crate) const fn colour32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// Converts a widget colour to egui's colour type (alpha is not premultiplied).
fn colour(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The data colours are built from the palette; their values must stay
    /// what they were before the palette existed.
    #[test]
    fn viewer_colours_keep_their_values() {
        let old = [
            Color32::from_rgb(0x4e, 0xa1, 0xff),
            Color32::from_rgb(0xff, 0x8c, 0x1a),
            Color32::from_rgb(0x3c, 0xc8, 0x6e),
            Color32::from_rgb(0xe8, 0x4a, 0x5f),
            Color32::from_rgb(0xb0, 0x7c, 0xf0),
            Color32::from_rgb(0xd8, 0xc8, 0x3a),
        ];
        assert_eq!(crate::RUN_COLORS, old);
        assert_eq!(crate::UNFINISHED, Color32::from_rgb(0xf0, 0x5a, 0x5a));
        assert_eq!(crate::FASTEST, Color32::from_rgb(0xc0, 0x6c, 0xff));
    }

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

    #[test]
    fn segoe_leads_the_proportional_family_when_installed() {
        if !(std::path::Path::new(SEGOE_FILE).exists()
            && std::path::Path::new(SEGOE_BOLD_FILE).exists())
        {
            return; // No Segoe UI here: the default fonts stay.
        }
        let ctx = egui::Context::default();
        install_segoe_fonts(&ctx);
        let input = crate::tests::util::raw_input(Vec2::new(100.0, 100.0), 0.0, Vec::new());
        crate::tests::util::run_frame(&ctx, input, |_| ());
        let families = ctx.fonts(|f| f.definitions().families.clone());
        let proportional = &families[&FontFamily::Proportional];
        assert_eq!(proportional[0], SEGOE);
        // The default fonts follow, for glyphs Segoe UI lacks.
        assert!(proportional.len() > 1);
        assert_eq!(families[&FontFamily::Name(SEGOE.into())][0], SEGOE);
        assert_eq!(
            families[&FontFamily::Name(SEGOE_BOLD.into())][0],
            SEGOE_BOLD
        );
    }
}
