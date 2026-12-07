//! The widget description stored in settings files.

use serde::{Deserialize, Serialize};
use tl_analysis::CommonChannel;

use crate::color::{Rgb, Rgba};
use crate::source::Source;

/// Rectangle in design units: pixels at 100 % scale and 96 DPI.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct URect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Size in design units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Default for Size {
    fn default() -> Self {
        Self { w: 240.0, h: 80.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Colour used when the value is at least `at`. Lists are sorted by `at`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Threshold {
    pub at: f32,
    pub color: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatStyle {
    /// Plain number.
    #[default]
    Number,
    /// Gear: `R`, `N`, `1`, ...
    Gear,
    /// Time as `m:ss.mmm`.
    Time,
    /// Signed time difference such as `+0.123`.
    Delta,
}

/// How a value becomes text.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Format {
    pub decimals: u8,
    pub prefix: String,
    pub suffix: String,
    pub style: FormatStyle,
}

/// One line of a graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphLine {
    pub source: Source,
    #[serde(default = "white")]
    pub color: Rgb,
    #[serde(default = "one")]
    pub width: f32,
}

/// What an element shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ElementKind {
    /// Fixed text.
    Label {
        #[serde(default)]
        text: String,
        #[serde(default = "default_px")]
        px: f32,
        #[serde(default)]
        bold: bool,
        #[serde(default = "white")]
        color: Rgb,
        #[serde(default)]
        align: Align,
    },
    /// A value as text.
    Value {
        source: Source,
        #[serde(default)]
        format: Format,
        #[serde(default = "default_px")]
        px: f32,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        align: Align,
        #[serde(default = "white")]
        color: Rgb,
        #[serde(default)]
        thresholds: Vec<Threshold>,
    },
    /// A value as a filled bar.
    Bar {
        source: Source,
        #[serde(default)]
        min: f32,
        #[serde(default = "hundred")]
        max: f32,
        #[serde(default)]
        orientation: Orientation,
        #[serde(default = "white")]
        color: Rgb,
        #[serde(default = "dark")]
        background: Rgb,
        #[serde(default)]
        thresholds: Vec<Threshold>,
    },
    /// Recent history of one or more values.
    Graph {
        #[serde(default)]
        sources: Vec<GraphLine>,
        #[serde(default = "ten")]
        seconds: f32,
        #[serde(default)]
        min: f32,
        #[serde(default = "hundred")]
        max: f32,
        #[serde(default)]
        grid: bool,
    },
    /// A row of rev lights.
    ShiftLights {
        #[serde(default = "rpm")]
        source: Source,
        /// `None` means `source` is already 0..100 %.
        #[serde(default = "max_rpm", with = "opt_source")]
        max_source: Option<Source>,
        #[serde(default = "default_lights")]
        count: u8,
        #[serde(default = "default_first")]
        first_pct: f32,
        #[serde(default = "default_last")]
        last_pct: f32,
        #[serde(default = "default_flash")]
        flash_pct: f32,
        /// Gradient stops, left to right.
        #[serde(default = "default_colors")]
        colors: Vec<Rgb>,
        #[serde(default = "dark")]
        off: Rgb,
    },
    /// A steering wheel turned by the steering input: rim and spokes only.
    SteeringWheel {
        /// Steering, -1 (full left) to 1 (full right).
        #[serde(default = "steering")]
        source: Source,
        /// Lock-to-lock rotation in degrees. `None`, or no value above 0,
        /// means `lock_deg`.
        #[serde(default = "steering_lock", with = "opt_source")]
        lock_source: Option<Source>,
        /// Lock used when `lock_source` gives none.
        #[serde(default = "default_lock")]
        lock_deg: f32,
        /// Rim and spokes.
        #[serde(default = "white")]
        color: Rgb,
        /// The mark at the top of the rim.
        #[serde(default = "default_marker")]
        marker: Rgb,
        #[serde(default = "default_rim_width")]
        rim_width: f32,
    },
}

/// An element placed in the widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    #[serde(default)]
    pub rect: URect,
    #[serde(flatten)]
    pub kind: ElementKind,
}

/// A channel calculated from others. See [`Widget::compile`] for parsing.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Computed {
    pub name: String,
    pub formula: String,
}

/// A user-defined overlay widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widget {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    /// Game ids the widget is shown for; empty means all games.
    pub games: Vec<String>,
    pub size: Size,
    pub background: Rgba,
    pub radius: f32,
    pub redraw_hz: u8,
    pub computed: Vec<Computed>,
    pub elements: Vec<Element>,
}

impl Default for Widget {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            enabled: true,
            games: Vec::new(),
            size: Size::default(),
            background: Rgba(0, 0, 0, 160),
            radius: 6.0,
            redraw_hz: 20,
            computed: Vec::new(),
            elements: Vec::new(),
        }
    }
}

impl Widget {
    /// All sources the elements refer to, without duplicates, in order of
    /// first use. Computed channels are returned as [`Source::Computed`];
    /// they are not expanded to the channels their formulas use.
    pub fn sources(&self) -> Vec<Source> {
        let mut out: Vec<Source> = Vec::new();
        let mut add = |s: &Source| {
            if !out.contains(s) {
                out.push(s.clone());
            }
        };
        for e in &self.elements {
            match &e.kind {
                ElementKind::Label { .. } => {}
                ElementKind::Value { source, .. } | ElementKind::Bar { source, .. } => add(source),
                ElementKind::Graph { sources, .. } => sources.iter().for_each(|l| add(&l.source)),
                ElementKind::ShiftLights {
                    source, max_source, ..
                } => {
                    add(source);
                    if let Some(m) = max_source {
                        add(m);
                    }
                }
                ElementKind::SteeringWheel {
                    source,
                    lock_source,
                    ..
                } => {
                    add(source);
                    if let Some(l) = lock_source {
                        add(l);
                    }
                }
            }
        }
        out
    }

    /// Whether the widget is shown for this game id.
    pub fn shows_for(&self, game: &str) -> bool {
        self.games.is_empty() || self.games.iter().any(|g| g == game)
    }
}

/// Generates the one-line functions named by `#[serde(default = "..")]`.
macro_rules! defaults {
    ($($name:ident: $ty:ty = $value:expr;)*) => {
        $(fn $name() -> $ty {
            $value
        })*
    };
}

defaults! {
    white: Rgb = Rgb::WHITE;
    dark: Rgb = Rgb(0x30, 0x30, 0x30);
    one: f32 = 1.0;
    ten: f32 = 10.0;
    hundred: f32 = 100.0;
    default_px: f32 = 16.0;
    rpm: Source = Source::Common(CommonChannel::Rpm);
    max_rpm: Option<Source> = Some(Source::Common(CommonChannel::MaxRpm));
    steering: Source = Source::Common(CommonChannel::Steering);
    steering_lock: Option<Source> = Some(Source::Common(CommonChannel::SteeringLock));
    default_lock: f32 = 540.0;
    default_marker: Rgb = Rgb(0xff, 0x60, 0x20);
    default_rim_width: f32 = 4.0;
    default_lights: u8 = 10;
    default_first: f32 = 70.0;
    default_last: f32 = 95.0;
    default_flash: f32 = 98.0;
    default_colors: Vec<Rgb> = vec![
        Rgb(0x30, 0xd0, 0x40),
        Rgb(0xff, 0xd0, 0x20),
        Rgb(0xff, 0x30, 0x30),
    ];
}

/// `Option<Source>` stored as a string; an empty string means `None`.
mod opt_source {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::source::Source;

    pub fn serialize<S: Serializer>(v: &Option<Source>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(src) => s.collect_str(src),
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Source>, D::Error> {
        let text = String::deserialize(d)?;
        if text.is_empty() {
            return Ok(None);
        }
        text.parse().map(Some).map_err(serde::de::Error::custom)
    }
}
