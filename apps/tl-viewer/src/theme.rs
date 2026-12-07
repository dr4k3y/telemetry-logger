//! The viewer's look: a dark "motorsport" theme and the chrome colours.
//!
//! Chrome colours (panels, buttons, messages, editor canvas) live here. Data
//! colours (run colours, gain and loss, the playhead, widget previews) are
//! kept apart, even when a value is the same.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme,
    ThemePreference,
    style::{Selection, Visuals, WidgetVisuals, Widgets},
    vec2,
};

/// Spacing scale: small.
pub const S: f32 = 4.0;
/// Spacing scale: medium.
pub const M: f32 = 8.0;
/// Spacing scale: large.
pub const L: f32 = 12.0;
/// Spacing scale: extra large.
pub const XL: f32 = 24.0;

/// The one accent colour: selection, links, focus.
pub const ACCENT: Color32 = Color32::from_rgb(0x3e, 0xb8, 0xcc);
/// Secondary text: hints, units, table headers.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8c, 0x93, 0x9d);
/// A result line or a good state.
pub const OK: Color32 = Color32::from_rgb(0x5c, 0xc8, 0x8a);
/// A warning line.
pub const WARN: Color32 = Color32::from_rgb(0xf0, 0xb4, 0x3c);
/// An error line.
pub const ERROR: Color32 = Color32::from_rgb(0xf2, 0x6d, 0x6d);
/// Fill of a button with a destructive action.
#[allow(dead_code, reason = "used by the danger button (T118)")]
pub const DANGER: Color32 = Color32::from_rgb(0xa8, 0x32, 0x3a);
/// Where a dragged plot will be dropped. Same value as the first run colour,
/// but chrome, not data.
#[allow(dead_code, reason = "plots.rs moves to it in T121")]
pub const DROP_LINE: Color32 = Color32::from_rgb(0x4e, 0xa1, 0xff);
/// Dots of a drag handle at rest.
#[allow(dead_code, reason = "plots.rs moves to it in T121")]
pub const GRIP: Color32 = Color32::from_gray(120);
/// Dots of a drag handle while it is hovered or dragged.
#[allow(dead_code, reason = "plots.rs moves to it in T121")]
pub const GRIP_ACTIVE: Color32 = Color32::from_gray(210);
/// Background of the overlay editor canvas.
#[allow(dead_code, reason = "the overlay editor moves to it in T124")]
pub const CANVAS_BG: Color32 = Color32::from_gray(24);
/// Grid lines on the overlay editor canvas (white, 14 of 255 opaque).
#[allow(dead_code, reason = "the overlay editor moves to it in T124")]
pub const CANVAS_GRID: Color32 = Color32::from_rgba_premultiplied(14, 14, 14, 14);

/// Background of panels.
const PANEL: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x22);
/// Background of windows: a step above the panels, so they float.
const WINDOW: Color32 = Color32::from_rgb(0x22, 0x26, 0x2b);
/// Background of text edits and scroll bars.
const EXTREME: Color32 = Color32::from_rgb(0x12, 0x14, 0x17);
/// Separators and window outlines.
const LINE: Color32 = Color32::from_rgb(0x33, 0x38, 0x40);
/// Background behind selected items: a dark accent, so the accent text on it
/// stays readable.
const SELECTION_BG: Color32 = Color32::from_rgb(0x17, 0x3f, 0x47);

/// Widget corner radius.
const WIDGET_RADIUS: u8 = 6;
/// Window corner radius.
const WINDOW_RADIUS: u8 = 8;

/// Applies the theme to `ctx`: always dark, whatever the Windows setting.
/// Call once at start-up. The overlay editor viewport shares the context,
/// so it gets the theme too.
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(ThemePreference::Dark);
    icons::install(ctx);
    ctx.style_mut_of(Theme::Dark, |style| {
        style.visuals = visuals();
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(20.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(14.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(M, S);
        spacing.button_padding = vec2(M, S);
        spacing.window_margin = Margin::same(L as i8);
        spacing.menu_margin = Margin::same(M as i8);
        // The collapsing header text starts at the indent, so its body lines
        // up with its title.
        spacing.indent = XL;
    });
}

/// Phosphor icons ("regular" variant) under the names the app uses.
///
/// Each icon is a one-glyph string, so it can sit in any label:
/// `format!("{} Open", icons::OPEN)`.
#[allow(
    dead_code,
    reason = "the icon set is declared in one place; later tasks use the rest"
)]
pub mod icons {
    use eframe::egui::{self, FontFamily};
    use egui_phosphor::regular as ph;

    /// Name of the icon font in the font definitions.
    pub(super) const FONT_NAME: &str = "phosphor";

    pub const OPEN: &str = ph::FOLDER_OPEN;
    pub const COMPARE: &str = ph::ARROWS_LEFT_RIGHT;
    pub const SETTINGS: &str = ph::GEAR;
    pub const FOLDER: &str = ph::FOLDER;
    pub const REFRESH: &str = ph::ARROWS_CLOCKWISE;
    pub const PLAY: &str = ph::PLAY;
    pub const PAUSE: &str = ph::PAUSE;
    pub const PREV: &str = ph::CARET_LEFT;
    pub const NEXT: &str = ph::CARET_RIGHT;
    pub const ADD: &str = ph::PLUS;
    pub const REMOVE: &str = ph::MINUS;
    pub const DELETE: &str = ph::TRASH;
    pub const EDIT: &str = ph::PENCIL_SIMPLE;
    pub const DUPLICATE: &str = ph::COPY;
    pub const EXPORT: &str = ph::UPLOAD_SIMPLE;
    pub const IMPORT: &str = ph::DOWNLOAD_SIMPLE;
    pub const UNDO: &str = ph::ARROW_COUNTER_CLOCKWISE;
    pub const REDO: &str = ph::ARROW_CLOCKWISE;
    pub const SAVE: &str = ph::FLOPPY_DISK;
    pub const WARNING: &str = ph::WARNING;
    pub const UPDATE: &str = ph::ARROW_CIRCLE_UP;
    pub const UP: &str = ph::CARET_UP;
    pub const DOWN: &str = ph::CARET_DOWN;

    /// Adds the icon font as the last fallback of the proportional family.
    /// The icons sit in the private use area, so no text font is shadowed,
    /// and it does not matter whether Segoe UI was added before or after.
    pub(super) fn install(ctx: &egui::Context) {
        let data = egui::FontData::from_static(egui_phosphor::Variant::Regular.font_bytes()).tweak(
            egui::FontTweak {
                // Keeps the icons level with the text next to them.
                y_offset_factor: 0.1,
                ..Default::default()
            },
        );
        ctx.add_font(egui::FontInsert::new(
            FONT_NAME,
            data,
            vec![egui::InsertFontFamily {
                family: FontFamily::Proportional,
                priority: egui::FontPriority::Lowest,
            }],
        ));
    }
}

/// Colours, strokes and corners of the dark theme.
fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    v.widgets = widgets();
    v.selection = Selection {
        bg_fill: SELECTION_BG,
        // Selected text, and the outline of a focused text edit.
        stroke: Stroke::new(1.0, ACCENT),
    };
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.weak_text_color = Some(TEXT_MUTED);
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    // Stripes: a touch lighter than whatever is below them.
    v.faint_bg_color = Color32::from_additive_luminance(6);
    v.extreme_bg_color = EXTREME;
    v.panel_fill = PANEL;
    v.window_fill = WINDOW;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(WINDOW_RADIUS);
    v.menu_corner_radius = CornerRadius::same(WIDGET_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    v
}

/// Widget looks per interaction state. Text gets brighter as the pointer
/// comes closer; a pressed or focused widget is outlined in the accent.
fn widgets() -> Widgets {
    let look = |weak_bg_fill, bg_fill, bg_stroke, fg_stroke| WidgetVisuals {
        weak_bg_fill,
        bg_fill,
        bg_stroke,
        corner_radius: CornerRadius::same(WIDGET_RADIUS),
        fg_stroke,
        expansion: 0.0,
    };
    let rgb = Color32::from_rgb;
    Widgets {
        // Labels, separators and frames.
        noninteractive: look(
            PANEL,
            PANEL,
            Stroke::new(1.0, LINE),
            Stroke::new(1.0, rgb(0xc4, 0xc9, 0xd0)),
        ),
        // Buttons and check boxes at rest.
        inactive: look(
            rgb(0x2c, 0x31, 0x38),
            rgb(0x35, 0x3a, 0x42),
            Stroke::new(1.0, rgb(0x38, 0x3e, 0x46)),
            Stroke::new(1.0, rgb(0xdd, 0xe1, 0xe6)),
        ),
        hovered: look(
            rgb(0x36, 0x3c, 0x45),
            rgb(0x3e, 0x44, 0x4d),
            Stroke::new(1.0, rgb(0x5b, 0x63, 0x6e)),
            Stroke::new(1.5, rgb(0xf3, 0xf5, 0xf7)),
        ),
        // Pressed, dragged or focused.
        active: look(
            rgb(0x2a, 0x30, 0x37),
            rgb(0x30, 0x38, 0x41),
            Stroke::new(1.0, ACCENT),
            Stroke::new(2.0, Color32::WHITE),
        ),
        // A combo box with its list open.
        open: look(
            rgb(0x2c, 0x31, 0x38),
            WINDOW,
            Stroke::new(1.0, LINE),
            Stroke::new(1.0, rgb(0xe3, 0xe6, 0xea)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast ratio of two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let lin = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The icon font is in the proportional family and `icons::PLAY` has
    /// width, with or without Segoe UI installed first.
    #[test]
    fn icons_work_in_the_proportional_family() {
        for segoe in [false, true] {
            let ctx = egui::Context::default();
            if segoe {
                crate::widget_preview::install_segoe_fonts(&ctx);
            }
            apply(&ctx);
            let mut width = 0.0;
            let mut listed = false;
            let input = crate::tests::util::raw_input(vec2(800.0, 600.0), 0.0, Vec::new());
            crate::tests::util::run_frame(&ctx, input, |ui| {
                let font = FontId::new(14.0, FontFamily::Proportional);
                width = ui.fonts_mut(|f| {
                    f.layout_no_wrap(icons::PLAY.to_owned(), font, Color32::WHITE)
                        .size()
                        .x
                });
                listed = ui.fonts(|f| {
                    f.definitions().families[&FontFamily::Proportional]
                        .iter()
                        .any(|name| name == icons::FONT_NAME)
                });
            });
            assert!(listed, "phosphor missing (segoe: {segoe})");
            assert!(width > 1.0, "PLAY has no width (segoe: {segoe})");
        }
    }

    #[test]
    fn apply_forces_the_dark_theme() {
        let ctx = egui::Context::default();
        ctx.set_theme(ThemePreference::Light);
        apply(&ctx);
        assert_eq!(ctx.options(|o| o.theme_preference), ThemePreference::Dark);
        assert_eq!(ctx.theme(), Theme::Dark);
        let style = ctx.global_style();
        assert!(style.visuals.dark_mode);
        assert_eq!(style.visuals.hyperlink_color, ACCENT);
        assert_eq!(style.visuals.selection.stroke.color, ACCENT);
        assert_eq!(style.visuals.widgets.active.bg_stroke.color, ACCENT);
        assert_eq!(style.visuals.window_corner_radius, CornerRadius::same(8));
        assert_eq!(
            style.visuals.widgets.inactive.corner_radius,
            CornerRadius::same(6)
        );
        assert_eq!(style.spacing.indent, XL);
        assert_eq!(style.text_styles[&TextStyle::Body].size, 14.0);
    }

    #[test]
    fn text_is_readable_on_its_background() {
        let v = visuals();
        assert!(contrast(v.text_color(), PANEL) >= 7.0);
        assert!(contrast(v.text_color(), WINDOW) >= 7.0);
        assert!(contrast(TEXT_MUTED, WINDOW) >= 4.5);
        assert!(
            contrast(
                v.widgets.inactive.text_color(),
                v.widgets.inactive.weak_bg_fill
            ) >= 7.0
        );
        // Selected rows and tabs: accent text on the selection fill.
        assert!(contrast(ACCENT, SELECTION_BG) >= 4.5);
        for c in [OK, WARN, ERROR, ACCENT] {
            assert!(contrast(c, WINDOW) >= 4.5, "{c:?}");
        }
        assert!(contrast(Color32::WHITE, DANGER) >= 4.5);
    }

    #[test]
    fn canvas_and_plot_chrome_keep_their_look() {
        // The values plots.rs and the overlay editor canvas use today.
        assert_eq!(DROP_LINE, Color32::from_rgb(0x4e, 0xa1, 0xff));
        assert_eq!(GRIP, Color32::from_gray(120));
        assert_eq!(GRIP_ACTIVE, Color32::from_gray(210));
        assert_eq!(CANVAS_BG, Color32::from_gray(24));
        assert_eq!(CANVAS_GRID, Color32::from_white_alpha(14));
    }
}
