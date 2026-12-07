//! Built-in widgets to start from. Each one uses common channels, so it
//! works in every game.

use crate::widget::Widget;

/// A built-in widget, as TOML text (the same format as an exported widget).
pub struct Template {
    pub name: &'static str,
    pub toml: &'static str,
}

/// The built-in widgets, in menu order.
pub const TEMPLATES: &[Template] = &[
    Template {
        name: "Speed and gear",
        toml: r##"
name = "Speed and gear"
enabled = true
games = []
background = "#14161ae0"
radius = 8.0
redraw_hz = 20

[size]
w = 260.0
h = 110.0

[[elements]]
kind = "value"
source = "common:gear"
px = 84.0
bold = true
align = "center"
color = "#f0f0f0"

[elements.rect]
x = 8.0
y = 8.0
w = 100.0
h = 94.0

[elements.format]
decimals = 0
prefix = ""
suffix = ""
style = "gear"

[[elements]]
kind = "value"
source = "common:speed"
px = 36.0
bold = true
align = "right"
color = "#f0f0f0"

[elements.rect]
x = 116.0
y = 30.0
w = 136.0
h = 50.0

[elements.format]
decimals = 0
prefix = ""
suffix = " km/h"
style = "number"
"##,
    },
    Template {
        name: "Pedals",
        toml: r##"
name = "Pedals"
enabled = true
games = []
background = "#14161ae0"
radius = 8.0
redraw_hz = 20

[size]
w = 216.0
h = 192.0

[[elements]]
kind = "bar"
source = "common:throttle"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#3cc86e"
background = "#2a2d33"

[elements.rect]
x = 8.0
y = 8.0
w = 40.0
h = 120.0

[[elements]]
kind = "bar"
source = "common:brake"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#e84a5f"
background = "#2a2d33"

[elements.rect]
x = 58.0
y = 8.0
w = 40.0
h = 120.0

[[elements]]
kind = "graph"
seconds = 10.0
min = 0.0
max = 100.0
grid = true

[elements.rect]
x = 8.0
y = 136.0
w = 200.0
h = 48.0

[[elements.sources]]
source = "common:throttle"
color = "#3cc86e"
width = 1.5

[[elements.sources]]
source = "common:brake"
color = "#e84a5f"
width = 1.5
"##,
    },
    Template {
        name: "RPM shift lights",
        toml: r##"
name = "RPM shift lights"
enabled = true
games = []
background = "#14161ae0"
radius = 8.0
redraw_hz = 20

[size]
w = 316.0
h = 102.0

[[computed]]
name = "rpm_pct"
formula = "rpm / max_rpm * 100"

[[elements]]
kind = "shift_lights"
source = "computed:rpm_pct"
max_source = ""
count = 12
first_pct = 80.0
last_pct = 95.0
flash_pct = 98.0
colors = ["#3cc86e", "#d8c83a", "#e84a5f"]
off = "#2a2d33"

[elements.rect]
x = 8.0
y = 8.0
w = 300.0
h = 28.0

[[elements]]
kind = "value"
source = "common:rpm"
px = 36.0
bold = true
align = "center"
color = "#f0f0f0"

[elements.rect]
x = 8.0
y = 44.0
w = 300.0
h = 50.0

[elements.format]
decimals = 0
prefix = ""
suffix = " rpm"
style = "number"
"##,
    },
    Template {
        name: "Pedal overlap",
        toml: r##"
name = "Pedal overlap"
enabled = true
games = []
background = "#14161ae0"
radius = 8.0
redraw_hz = 20

[size]
w = 236.0
h = 86.0

[[computed]]
name = "overlap"
formula = "min(throttle, brake)"

[[elements]]
kind = "value"
source = "computed:overlap"
px = 36.0
bold = true
align = "center"
color = "#f0f0f0"

[elements.rect]
x = 8.0
y = 8.0
w = 220.0
h = 50.0

[elements.format]
decimals = 1
prefix = ""
suffix = " %"
style = "number"

[[elements.thresholds]]
at = 5.0
color = "#e84a5f"

[[elements]]
kind = "label"
text = "PEDAL OVERLAP"
px = 14.0
bold = false
color = "#9a9ea6"
align = "center"

[elements.rect]
x = 8.0
y = 58.0
w = 220.0
h = 20.0
"##,
    },
    Template {
        name: "Steering wheel",
        toml: r##"
name = "Steering wheel"
enabled = true
games = []
background = "#14161ae0"
radius = 8.0
redraw_hz = 30

[size]
w = 216.0
h = 116.0

[[elements]]
kind = "bar"
source = "common:brake"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#e84a5f"
background = "#2a2d33"

[elements.rect]
x = 8.0
y = 8.0
w = 14.0
h = 100.0

[[elements]]
kind = "steering_wheel"
source = "common:steering"
lock_source = "common:steering_lock"
lock_deg = 540.0
color = "#f0f0f0"
marker = "#ff8c1a"
rim_width = 4.0

[elements.rect]
x = 58.0
y = 8.0
w = 100.0
h = 100.0

[[elements]]
kind = "bar"
source = "common:throttle"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#3cc86e"
background = "#2a2d33"

[elements.rect]
x = 194.0
y = 8.0
w = 14.0
h = 100.0
"##,
    },
];

/// Parses a template into a widget. The id is 0; the caller gives it a
/// free one.
pub fn template_widget(t: &Template) -> Result<Widget, String> {
    toml::from_str(t.toml).map_err(|e| format!("template {:?}: {e}", t.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ElementKind, Rgb, palette};

    #[test]
    fn every_template_is_valid() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(w.name, t.name);
            assert!(!w.elements.is_empty(), "{}", t.name);
            let (_, errors) = w.compile();
            assert!(errors.is_empty(), "{}: {errors:?}", t.name);
            for e in &w.elements {
                let r = e.rect;
                assert!(r.x >= 0.0 && r.y >= 0.0, "{}: {r:?}", t.name);
                assert!(r.x + r.w <= w.size.w, "{}: {r:?}", t.name);
                assert!(r.y + r.h <= w.size.h, "{}: {r:?}", t.name);
            }
            let text = toml::to_string_pretty(&w).unwrap();
            let back: Widget = toml::from_str(&text).unwrap();
            assert_eq!(w, back, "{}\n{text}", t.name);
        }
    }

    /// Colours a template may use: the palette (data colours).
    fn palette_colours() -> Vec<Rgb> {
        let mut all = palette::RUN_COLORS.to_vec();
        all.extend([
            palette::GAIN,
            palette::LOSS,
            palette::BEST,
            palette::UNFINISHED,
            palette::BACKGROUND,
            palette::TEXT,
            palette::DIM,
            palette::BAR_BACK,
        ]);
        all
    }

    fn element_colours(kind: &ElementKind) -> Vec<Rgb> {
        match kind {
            ElementKind::Label { color, .. } => vec![*color],
            ElementKind::Value {
                color, thresholds, ..
            } => std::iter::once(*color)
                .chain(thresholds.iter().map(|t| t.color))
                .collect(),
            ElementKind::Bar {
                color,
                background,
                thresholds,
                ..
            } => [*color, *background]
                .into_iter()
                .chain(thresholds.iter().map(|t| t.color))
                .collect(),
            ElementKind::Graph { sources, .. } => sources.iter().map(|s| s.color).collect(),
            ElementKind::ShiftLights { colors, off, .. } => {
                colors.iter().copied().chain([*off]).collect()
            }
            ElementKind::SteeringWheel { color, marker, .. } => vec![*color, *marker],
        }
    }

    #[test]
    fn templates_share_background_and_radius() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            assert_eq!(
                w.background,
                palette::BACKGROUND.with_alpha(0xe0),
                "{}",
                t.name
            );
            assert_eq!(w.radius, 8.0, "{}", t.name);
        }
    }

    #[test]
    fn templates_keep_the_padding_and_the_text_scale() {
        const PAD: f32 = 8.0;
        const TEXT_SIZES: [f32; 4] = [14.0, 20.0, 36.0, 84.0];
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            for e in &w.elements {
                let r = e.rect;
                assert!(r.x >= PAD && r.y >= PAD, "{}: {r:?}", t.name);
                assert!(r.x + r.w + PAD <= w.size.w, "{}: {r:?}", t.name);
                assert!(r.y + r.h + PAD <= w.size.h, "{}: {r:?}", t.name);
                if let ElementKind::Label { px, .. } | ElementKind::Value { px, .. } = &e.kind {
                    assert!(TEXT_SIZES.contains(px), "{}: {px}", t.name);
                }
            }
        }
    }

    #[test]
    fn template_colours_come_from_the_palette() {
        let allowed = palette_colours();
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            for e in &w.elements {
                for c in element_colours(&e.kind) {
                    assert!(allowed.contains(&c), "{}: {c:?}", t.name);
                }
            }
        }
    }
}
