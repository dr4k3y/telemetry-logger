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
background = "#000000a0"
radius = 6.0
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
color = "#ffffff"

[elements.rect]
x = 0.0
y = 0.0
w = 110.0
h = 110.0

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
color = "#ffffff"

[elements.rect]
x = 120.0
y = 30.0
w = 130.0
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
background = "#000000a0"
radius = 6.0
redraw_hz = 20

[size]
w = 200.0
h = 180.0

[[elements]]
kind = "bar"
source = "common:throttle"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#30d040"
background = "#303030"

[elements.rect]
x = 0.0
y = 0.0
w = 40.0
h = 120.0

[[elements]]
kind = "bar"
source = "common:brake"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#ff3030"
background = "#303030"

[elements.rect]
x = 50.0
y = 0.0
w = 40.0
h = 120.0

[[elements]]
kind = "graph"
seconds = 10.0
min = 0.0
max = 100.0
grid = true

[elements.rect]
x = 0.0
y = 130.0
w = 200.0
h = 48.0

[[elements.sources]]
source = "common:throttle"
color = "#30d040"
width = 1.5

[[elements.sources]]
source = "common:brake"
color = "#ff3030"
width = 1.5
"##,
    },
    Template {
        name: "RPM shift lights",
        toml: r##"
name = "RPM shift lights"
enabled = true
games = []
background = "#000000a0"
radius = 6.0
redraw_hz = 20

[size]
w = 300.0
h = 90.0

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
colors = ["#30d040", "#ffd020", "#ff3030"]
off = "#303030"

[elements.rect]
x = 0.0
y = 0.0
w = 300.0
h = 28.0

[[elements]]
kind = "value"
source = "common:rpm"
px = 36.0
bold = true
align = "center"
color = "#ffffff"

[elements.rect]
x = 0.0
y = 36.0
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
background = "#000000a0"
radius = 6.0
redraw_hz = 20

[size]
w = 220.0
h = 70.0

[[computed]]
name = "overlap"
formula = "min(throttle, brake)"

[[elements]]
kind = "value"
source = "computed:overlap"
px = 36.0
bold = true
align = "center"
color = "#ffffff"

[elements.rect]
x = 0.0
y = 0.0
w = 220.0
h = 50.0

[elements.format]
decimals = 1
prefix = ""
suffix = " %"
style = "number"

[[elements.thresholds]]
at = 5.0
color = "#ff3030"

[[elements]]
kind = "label"
text = "PEDAL OVERLAP"
px = 12.0
bold = false
color = "#a0a0a0"
align = "center"

[elements.rect]
x = 0.0
y = 50.0
w = 220.0
h = 18.0
"##,
    },
    Template {
        name: "Steering wheel",
        toml: r##"
name = "Steering wheel"
enabled = true
games = []
background = "#000000a0"
radius = 6.0
redraw_hz = 30

[size]
w = 200.0
h = 110.0

[[elements]]
kind = "bar"
source = "common:brake"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#ff3030"
background = "#303030"

[elements.rect]
x = 10.0
y = 5.0
w = 14.0
h = 100.0

[[elements]]
kind = "steering_wheel"
source = "common:steering"
lock_source = "common:steering_lock"
lock_deg = 540.0
color = "#ffffff"
marker = "#ff6020"
rim_width = 4.0

[elements.rect]
x = 50.0
y = 5.0
w = 100.0
h = 100.0

[[elements]]
kind = "bar"
source = "common:throttle"
min = 0.0
max = 100.0
orientation = "vertical"
color = "#30d040"
background = "#303030"

[elements.rect]
x = 176.0
y = 5.0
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

    #[test]
    fn every_template_parses() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(w.name, t.name);
            assert!(!w.elements.is_empty(), "{}", t.name);
        }
    }

    #[test]
    fn every_template_compiles_without_errors() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            let (_, errors) = w.compile();
            assert!(errors.is_empty(), "{}: {errors:?}", t.name);
        }
    }

    #[test]
    fn every_element_is_inside_the_widget() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            for e in &w.elements {
                let r = e.rect;
                assert!(r.x >= 0.0 && r.y >= 0.0, "{}: {r:?}", t.name);
                assert!(r.x + r.w <= w.size.w, "{}: {r:?}", t.name);
                assert!(r.y + r.h <= w.size.h, "{}: {r:?}", t.name);
            }
        }
    }

    #[test]
    fn every_template_round_trips_through_toml() {
        for t in TEMPLATES {
            let w = template_widget(t).unwrap();
            let text = toml::to_string_pretty(&w).unwrap();
            let back: Widget = toml::from_str(&text).unwrap();
            assert_eq!(w, back, "{}\n{text}", t.name);
        }
    }
}
