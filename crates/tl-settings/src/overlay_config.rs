//! `[overlays.*]` in `config.toml`: settings of the in-game overlays, shared
//! by the overlay program (`tl-overlay`), the logger (starts it) and the
//! viewer (edits them).

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::Config;

/// Allowed values.
pub const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;
pub const OPACITY_RANGE: std::ops::RangeInclusive<f32> = 0.2..=1.0;
pub const BAR_RANGE_S: std::ops::RangeInclusive<f64> = 0.2..=10.0;
/// Allowed values for custom widgets.
pub const WIDGET_SIZE_RANGE: std::ops::RangeInclusive<f32> = 10.0..=2000.0;
pub const WIDGET_HZ_RANGE: std::ops::RangeInclusive<u8> = 5..=30;
pub const WIDGET_RADIUS_RANGE: std::ops::RangeInclusive<f32> = 0.0..=50.0;
/// Allowed lock-to-lock steering rotation (degrees) in the per-car table.
pub const STEERING_LOCK_RANGE: std::ops::RangeInclusive<f32> = 90.0..=1440.0;
/// Used by [`SteeringLock::clamped`] for a value that is not a number.
const STEERING_LOCK_DEFAULT: f32 = 540.0;

/// Every overlay has its own section; new overlays add a field here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaysSection {
    /// Time delta against the fastest known run (`[overlays.delta]`).
    pub delta: DeltaOverlay,
    /// User-built widgets (`[[overlays.widgets]]`).
    pub widgets: Vec<CustomWidgetConfig>,
    /// Lock-to-lock steering wheel rotation per car, for games that do not
    /// publish it (`[[overlays.steering_locks]]`). See
    /// [`OverlaysSection::steering_lock`].
    pub steering_locks: Vec<SteeringLock>,
}

/// [`OverlaysSection::steering_lock`] on a table.
pub fn steering_lock_in(locks: &[SteeringLock], game: &str, car: &str) -> Option<f32> {
    let car = car.trim();
    locks
        .iter()
        .find(|l| l.game == game && l.car.trim().eq_ignore_ascii_case(car))
        .map(|l| l.degrees)
        .filter(|d| d.is_finite() && *d > 0.0)
}

/// One row of the per-car steering lock table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteeringLock {
    /// Game id (`acr`, `lmu`), the same as in recordings.
    pub game: String,
    /// Car name, the same value recordings store as `car`.
    pub car: String,
    /// Lock-to-lock rotation of the wheel in degrees.
    pub degrees: f32,
}

impl Default for SteeringLock {
    fn default() -> Self {
        Self {
            game: String::new(),
            car: String::new(),
            degrees: STEERING_LOCK_DEFAULT,
        }
    }
}

impl SteeringLock {
    /// The row with `degrees` in [`STEERING_LOCK_RANGE`].
    pub fn clamped(&self) -> Self {
        let degrees = if self.degrees.is_finite() {
            self.degrees
                .clamp(*STEERING_LOCK_RANGE.start(), *STEERING_LOCK_RANGE.end())
        } else {
            STEERING_LOCK_DEFAULT
        };
        Self {
            degrees,
            ..self.clone()
        }
    }
}

impl OverlaysSection {
    /// Whether any overlay is switched on (the logger then starts `tl-overlay`).
    pub fn any_enabled(&self) -> bool {
        self.delta.enabled || self.widgets.iter().any(|w| w.widget.enabled)
    }

    /// Lock-to-lock steering rotation of `car` in `game` from the table.
    ///
    /// `game` must match exactly; `car` is compared after trimming and
    /// ignoring case. The first matching row wins. A row whose degrees are
    /// not a positive number is ignored.
    pub fn steering_lock(&self, game: &str, car: &str) -> Option<f32> {
        steering_lock_in(&self.steering_locks, game, car)
    }

    /// Placement of an overlay, if it exists.
    pub fn placement(&self, id: WidgetId) -> Option<Placement> {
        match id {
            WidgetId::Delta => Some(self.delta.placement),
            WidgetId::Custom(n) => self.widget(n).map(|w| w.placement),
        }
    }

    /// Mutable placement of an overlay, if it exists.
    pub fn placement_mut(&mut self, id: WidgetId) -> Option<&mut Placement> {
        match id {
            WidgetId::Delta => Some(&mut self.delta.placement),
            WidgetId::Custom(n) => self
                .widgets
                .iter_mut()
                .find(|w| w.widget.id == n)
                .map(|w| &mut w.placement),
        }
    }

    /// Mutable opacity of an overlay, if it exists.
    pub fn opacity_mut(&mut self, id: WidgetId) -> Option<&mut f32> {
        match id {
            WidgetId::Delta => Some(&mut self.delta.opacity),
            WidgetId::Custom(n) => self
                .widgets
                .iter_mut()
                .find(|w| w.widget.id == n)
                .map(|w| &mut w.opacity),
        }
    }

    /// The id for a new custom widget: one more than the largest in use.
    pub fn next_widget_id(&self) -> u32 {
        self.widgets
            .iter()
            .map(|w| w.widget.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// The custom widget with this id, if any.
    pub fn widget(&self, id: u32) -> Option<&CustomWidgetConfig> {
        self.widgets.iter().find(|w| w.widget.id == id)
    }

    /// The settings with every value in its allowed range.
    pub fn clamped(&self) -> Self {
        Self {
            delta: self.delta.clamped(),
            widgets: self
                .widgets
                .iter()
                .map(CustomWidgetConfig::clamped)
                .collect(),
            steering_locks: self
                .steering_locks
                .iter()
                .map(SteeringLock::clamped)
                .collect(),
        }
    }
}

/// Which overlay a placement belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetId {
    /// The built-in time delta.
    Delta,
    /// A custom widget, by [`tl_widgets::Widget::id`].
    Custom(u32),
}

/// A user-built widget: the model from `tl-widgets` plus where it is shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomWidgetConfig {
    #[serde(flatten)]
    pub widget: tl_widgets::Widget,
    #[serde(flatten)]
    pub placement: Placement,
    pub opacity: f32,
}

impl Default for CustomWidgetConfig {
    fn default() -> Self {
        Self {
            widget: tl_widgets::Widget::default(),
            placement: Placement::default(),
            opacity: 0.85,
        }
    }
}

impl CustomWidgetConfig {
    /// Size in pixels on a monitor with `dpi`.
    pub fn size_px(&self, dpi: u32) -> (i32, i32) {
        size_px(
            (self.widget.size.w, self.widget.size.h),
            self.placement.scale,
            dpi,
        )
    }

    /// The settings with every value in its allowed range.
    pub fn clamped(&self) -> Self {
        let d = Self::default();
        let p = Placement::default();
        let mut widget = self.widget.clone();
        widget.size.w = clamp_or(widget.size.w, WIDGET_SIZE_RANGE, d.widget.size.w);
        widget.size.h = clamp_or(widget.size.h, WIDGET_SIZE_RANGE, d.widget.size.h);
        widget.redraw_hz = clamp_or(widget.redraw_hz, WIDGET_HZ_RANGE, d.widget.redraw_hz);
        widget.radius = clamp_or(widget.radius, WIDGET_RADIUS_RANGE, d.widget.radius);
        Self {
            widget,
            placement: Placement {
                x: clamp_or(self.placement.x, 0.0..=1.0, p.x),
                y: clamp_or(self.placement.y, 0.0..=1.0, p.y),
                scale: clamp_or(self.placement.scale, SCALE_RANGE, p.scale),
                ..self.placement
            },
            opacity: clamp_or(self.opacity, OPACITY_RANGE, d.opacity),
        }
    }
}

/// What the delta is measured against. Whatever is chosen, a faster run of
/// the current session takes over as the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceMode {
    /// The best run of the current session.
    #[default]
    Session,
    /// The fastest run of a chosen recording (if it is of the same stage).
    File,
    /// The fastest run of the stage among the recordings in the folder.
    Folder,
}

/// Where the overlay is and how big.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// Monitor (0 = primary, then from left to right).
    pub monitor: usize,
    /// Position as a fraction of the room left on the monitor: 0 = left
    /// (top) edge, 1 = right (bottom) edge, 0.5 = centred. Survives a change
    /// of resolution and keeps the overlay on screen.
    pub x: f64,
    pub y: f64,
    pub scale: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            monitor: 0,
            x: 0.5,
            y: 0.08,
            scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeltaOverlay {
    pub enabled: bool,
    pub reference: ReferenceMode,
    /// Recording for [`ReferenceMode::File`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_file: Option<PathBuf>,
    /// Bar from -`bar_range_s` to +`bar_range_s`.
    pub show_bar: bool,
    pub bar_range_s: f64,
    /// Reference time and where it comes from.
    pub show_reference: bool,
    /// Reference time plus the current delta.
    pub show_predicted: bool,
    /// Result after the finish line, until the next run is under way.
    pub show_final: bool,
    /// Keys stay at the top level of `[overlays.delta]`.
    #[serde(flatten)]
    pub placement: Placement,
    pub opacity: f32,
}

impl Default for DeltaOverlay {
    fn default() -> Self {
        Self {
            enabled: false,
            reference: ReferenceMode::Session,
            reference_file: None,
            show_bar: true,
            bar_range_s: 2.0,
            show_reference: true,
            show_predicted: true,
            show_final: true,
            placement: Placement::default(),
            opacity: 0.85,
        }
    }
}

/// Layout of the delta overlay in design units (pixels at 100 % scale on a
/// 96 DPI monitor). Shared by the overlay and the viewer's placement preview.
pub mod delta_layout {
    pub const WIDTH: f32 = 250.0;
    pub const PAD: f32 = 8.0;
    pub const MAIN_H: f32 = 44.0;
    pub const BAR_GAP: f32 = 4.0;
    pub const BAR_H: f32 = 10.0;
    pub const INFO_H: f32 = 20.0;
}

impl DeltaOverlay {
    /// Whether the small line under the delta is shown.
    pub fn shows_info(&self) -> bool {
        self.show_reference || self.show_predicted || self.show_final
    }

    /// Size of the overlay in design units ([`delta_layout`]).
    pub fn size_units(&self) -> (f32, f32) {
        use delta_layout::*;
        let mut h = PAD * 2.0 + MAIN_H;
        if self.show_bar {
            h += BAR_GAP + BAR_H;
        }
        if self.shows_info() {
            h += INFO_H;
        }
        (WIDTH, h)
    }

    /// Pixels per design unit on a monitor with `dpi`.
    pub fn unit_px(&self, dpi: u32) -> f32 {
        unit_px(self.placement.scale, dpi)
    }

    /// Size in pixels on a monitor with `dpi`.
    pub fn size_px(&self, dpi: u32) -> (i32, i32) {
        size_px(self.size_units(), self.placement.scale, dpi)
    }

    /// The settings with every value in its allowed range.
    pub fn clamped(&self) -> Self {
        let d = Self::default();
        let p = Placement::default();
        Self {
            bar_range_s: clamp_or(self.bar_range_s, BAR_RANGE_S, d.bar_range_s),
            placement: Placement {
                x: clamp_or(self.placement.x, 0.0..=1.0, p.x),
                y: clamp_or(self.placement.y, 0.0..=1.0, p.y),
                scale: clamp_or(self.placement.scale, SCALE_RANGE, p.scale),
                ..self.placement
            },
            opacity: clamp_or(self.opacity, OPACITY_RANGE, d.opacity),
            ..self.clone()
        }
    }
}

/// Pixels per design unit at `scale` on a monitor with `dpi`.
pub fn unit_px(scale: f32, dpi: u32) -> f32 {
    scale * dpi as f32 / 96.0
}

/// Size in pixels of a widget of `units` (design units) at `scale` on a
/// monitor with `dpi`.
pub fn size_px(units: (f32, f32), scale: f32, dpi: u32) -> (i32, i32) {
    let unit = unit_px(scale, dpi);
    (
        (units.0 * unit).round() as i32,
        (units.1 * unit).round() as i32,
    )
}

fn clamp_or<T: PartialOrd + Copy>(v: T, range: std::ops::RangeInclusive<T>, default: T) -> T {
    // NaN compares false everywhere: use the default.
    if v.partial_cmp(range.start()).is_none() {
        default
    } else if v < *range.start() {
        *range.start()
    } else if v > *range.end() {
        *range.end()
    } else {
        v
    }
}

/// Screen area `(left, top, width, height)` in pixels.
pub type Area = (i32, i32, i32, i32);

/// Top-left corner of an overlay of `size` placed at the fractions `(x, y)`
/// of `area`: always fully inside it (when it fits).
pub fn place(area: Area, size: (i32, i32), x: f64, y: f64) -> (i32, i32) {
    let room = |total: i32, len: i32| f64::from((total - len).max(0));
    let (x, y) = (clamp_or(x, 0.0..=1.0, 0.5), clamp_or(y, 0.0..=1.0, 0.5));
    (
        area.0 + (x * room(area.2, size.0)).round() as i32,
        area.1 + (y * room(area.3, size.1)).round() as i32,
    )
}

/// Fractions for an overlay of `size` whose top-left corner is at `pos`
/// (the inverse of [`place`], clamped to the area).
pub fn fractions(area: Area, size: (i32, i32), pos: (i32, i32)) -> (f64, f64) {
    let frac = |start: i32, total: i32, len: i32, p: i32| {
        let room = total - len;
        if room <= 0 {
            0.5
        } else {
            (f64::from(p - start) / f64::from(room)).clamp(0.0, 1.0)
        }
    };
    (
        frac(area.0, area.2, size.0, pos.0),
        frac(area.1, area.3, size.1, pos.1),
    )
}

/// Store a new position and size of the delta overlay in the settings file,
/// changing nothing else (the viewer may have saved other settings).
pub fn save_delta_placement(path: &Path, placement: Placement) -> Result<()> {
    save_widget_placement(path, WidgetId::Delta, placement)
}

/// Store a new placement of one overlay in the settings file, changing
/// nothing else. Does nothing if the custom widget no longer exists.
pub fn save_widget_placement(path: &Path, id: WidgetId, placement: Placement) -> Result<()> {
    Config::edit(path, |c| {
        if let Some(p) = c.overlays.placement_mut(id) {
            *p = placement;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_keeps_the_overlay_on_screen() {
        let area = (1920, 0, 2560, 1440);
        assert_eq!(place(area, (200, 100), 0.0, 0.0), (1920, 0));
        assert_eq!(place(area, (200, 100), 1.0, 1.0), (1920 + 2360, 1340));
        assert_eq!(place(area, (200, 100), 0.5, 0.5), (1920 + 1180, 670));
        assert_eq!(place(area, (200, 100), 7.0, f64::NAN), (1920 + 2360, 670));
        // Larger than the screen: pinned to the corner.
        assert_eq!(place((0, 0, 100, 100), (300, 300), 0.7, 0.7), (0, 0));
        // Round trip, also after a change of resolution.
        let (x, y) = fractions(area, (200, 100), (1920 + 590, 335));
        assert!((x - 0.25).abs() < 1e-9 && (y - 0.25).abs() < 1e-9);
        assert_eq!(place((0, 0, 1280, 720), (200, 100), x, y), (270, 155));
        assert_eq!(fractions(area, (200, 100), (0, -50)), (0.0, 0.0));
    }

    #[test]
    fn values_are_clamped() {
        let d = DeltaOverlay {
            placement: Placement {
                scale: 100.0,
                x: -1.0,
                ..Placement::default()
            },
            opacity: f32::NAN,
            bar_range_s: 0.0,
            ..DeltaOverlay::default()
        }
        .clamped();
        assert_eq!(d.placement.scale, 3.0);
        assert_eq!(d.opacity, 0.85);
        assert_eq!(d.placement.x, 0.0);
        assert_eq!(d.bar_range_s, 0.2);
    }

    #[test]
    fn section_round_trip_and_defaults() {
        let c: Config = toml::from_str(
            "[overlays.delta]\nenabled = true\nreference = 'file'\nreference_file = 'C:\\\\a.tlr'\n",
        )
        .unwrap();
        let d = &c.overlays.delta;
        assert!(d.enabled);
        assert_eq!(d.reference, ReferenceMode::File);
        assert_eq!(d.reference_file.as_deref(), Some(Path::new(r"C:\a.tlr")));
        assert_eq!(d.placement, Placement::default());
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[overlays.delta]"), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
        assert!(!Config::default().overlays.any_enabled());
    }

    fn lock(game: &str, car: &str, degrees: f32) -> SteeringLock {
        SteeringLock {
            game: game.into(),
            car: car.into(),
            degrees,
        }
    }

    #[test]
    fn steering_lock_lookup() {
        let o = OverlaysSection {
            steering_locks: vec![
                lock("acr", "  Porsche 911 GT3 ", 900.0),
                lock("acr", "porsche 911 gt3", 720.0),
                lock("lmu", "Oreca 07", 480.0),
                lock("acr", "Broken", 0.0),
            ],
            ..OverlaysSection::default()
        };
        // Trimmed and case-insensitive; the first row wins.
        assert_eq!(o.steering_lock("acr", "PORSCHE 911 GT3"), Some(900.0));
        assert_eq!(o.steering_lock("acr", " porsche 911 gt3	"), Some(900.0));
        // The game must match exactly.
        assert_eq!(o.steering_lock("lmu", "Porsche 911 GT3"), None);
        assert_eq!(o.steering_lock("ACR", "Porsche 911 GT3"), None);
        assert_eq!(o.steering_lock("lmu", "oreca 07"), Some(480.0));
        assert_eq!(o.steering_lock("acr", "Unknown"), None);
        assert_eq!(o.steering_lock("acr", ""), None);
        // Not a usable value.
        assert_eq!(o.steering_lock("acr", "Broken"), None);
        assert_eq!(OverlaysSection::default().steering_lock("acr", "x"), None);
    }

    #[test]
    fn steering_locks_round_trip_and_old_files_load() {
        let old: Config = toml::from_str(
            "[overlays.delta]
enabled = true
",
        )
        .unwrap();
        assert!(old.overlays.steering_locks.is_empty());
        let none: Config = toml::from_str("").unwrap();
        assert!(none.overlays.steering_locks.is_empty());

        let mut c = Config::default();
        c.overlays.steering_locks = vec![
            lock("acr", "Porsche 911 GT3", 900.0),
            lock("lmu", "Oreca 07", 480.0),
        ];
        // A table alone does not switch an overlay on.
        assert!(!c.overlays.any_enabled());
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[[overlays.steering_locks]]"), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);

        let c: Config = toml::from_str(
            "[[overlays.steering_locks]]
game = 'acr'
car = 'X'
degrees = 99999

[[overlays.steering_locks]]
game = 'acr'
car = 'Y'
",
        )
        .unwrap();
        let o = c.overlays.clamped();
        assert_eq!(o.steering_locks[0].degrees, 1440.0);
        // A missing value gets the default.
        assert_eq!(o.steering_locks[1].degrees, 540.0);
        assert_eq!(lock("a", "b", 10.0).clamped().degrees, 90.0);
        assert_eq!(lock("a", "b", f32::NAN).clamped().degrees, 540.0);
    }

    #[test]
    fn placement_is_saved_without_touching_other_settings() {
        let path =
            std::env::temp_dir().join(format!("tl-overlay-place-{}.toml", std::process::id()));
        let mut c = Config::default();
        c.capture.zstd_level = 4;
        c.overlays.delta.enabled = true;
        c.save(&path).unwrap();
        let placement = Placement {
            monitor: 1,
            x: 0.2,
            y: 0.9,
            scale: 1.5,
        };
        save_delta_placement(&path, placement).unwrap();
        let back = Config::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.capture.zstd_level, 4);
        assert!(back.overlays.delta.enabled);
        assert_eq!(back.overlays.delta.placement, placement);
    }

    #[test]
    fn old_config_text_loads() {
        let c: Config = toml::from_str(
            "[overlays.delta]
enabled = true
monitor = 1
x = 0.25
y = 1
scale = 1.5
opacity = 0.7
",
        )
        .unwrap();
        let d = &c.overlays.delta;
        assert!(d.enabled);
        assert_eq!(d.placement.monitor, 1);
        assert_eq!(d.placement.x, 0.25);
        assert_eq!(d.placement.y, 1.0);
        assert_eq!(d.placement.scale, 1.5);
        assert_eq!(d.opacity, 0.7);
    }

    #[test]
    fn missing_placement_keys_give_defaults() {
        let c: Config = toml::from_str(
            "[overlays.delta]
enabled = true
",
        )
        .unwrap();
        assert_eq!(c.overlays.delta.placement, Placement::default());
        assert_eq!(Placement::default().monitor, 0);
        assert_eq!(Placement::default().x, 0.5);
        assert_eq!(Placement::default().y, 0.08);
        assert_eq!(Placement::default().scale, 1.0);
    }

    #[test]
    fn placement_keys_stay_at_the_top_level_in_order() {
        let text = toml::to_string(&DeltaOverlay::default()).unwrap();
        assert!(!text.contains("[placement]"), "{text}");
        for line in ["monitor = 0", "x = 0.5", "y = 0.08", "scale = 1.0"] {
            assert!(text.lines().any(|l| l == line), "{line} missing in {text}");
        }
        let at = |key: &str| text.find(key).unwrap_or_else(|| panic!("{key} missing"));
        assert!(at("monitor = ") < at("opacity = "), "{text}");
    }

    #[test]
    fn size_in_pixels_follows_scale_and_dpi() {
        let d = DeltaOverlay::default();
        let (uw, uh) = d.size_units();
        assert_eq!(d.size_px(96), ((uw) as i32, (uh) as i32));
        let big = DeltaOverlay {
            placement: Placement {
                scale: 2.0,
                ..Placement::default()
            },
            ..DeltaOverlay::default()
        };
        assert_eq!(
            big.size_px(144),
            (((uw * 3.0).round()) as i32, ((uh * 3.0).round()) as i32)
        );
        assert_eq!(big.unit_px(144), 3.0);
    }

    #[test]
    fn size_free_function_matches_delta_results() {
        let d = DeltaOverlay {
            placement: Placement {
                scale: 1.75,
                ..Placement::default()
            },
            ..DeltaOverlay::default()
        };
        for dpi in [96, 120, 144, 192] {
            assert_eq!(unit_px(1.75, dpi), d.unit_px(dpi));
            assert_eq!(
                size_px(d.size_units(), 1.75, dpi),
                d.size_px(dpi),
                "dpi {dpi}"
            );
        }
    }

    #[test]
    fn old_config_without_widgets_loads_with_empty_list() {
        let c: Config = toml::from_str(
            "[overlays.delta]
enabled = true
x = 0.25
",
        )
        .unwrap();
        assert!(c.overlays.widgets.is_empty());
        assert!(c.overlays.delta.enabled);
        assert_eq!(c.overlays.delta.placement.x, 0.25);
    }

    /// Two custom widgets: one with a computed channel and a value element,
    /// one minimal.
    const TWO_WIDGETS: &str = r#"
[overlays.delta]
enabled = true

[[overlays.widgets]]
id = 1
name = "Pedals"
enabled = true
games = ["acr"]
redraw_hz = 20
radius = 6.0
opacity = 0.7
monitor = 1
x = 0.1
y = 0.9
scale = 1.25

[overlays.widgets.size]
w = 300.0
h = 90.0

[[overlays.widgets.computed]]
name = "balance"
formula = "throttle - brake"

[[overlays.widgets.elements]]
kind = "value"
source = "computed:balance"
px = 20.0

[[overlays.widgets]]
id = 2
name = "Minimal"
"#;

    #[test]
    fn custom_widgets_round_trip() {
        let c: Config = toml::from_str(TWO_WIDGETS).unwrap();
        assert_eq!(c.overlays.widgets.len(), 2);
        let first = &c.overlays.widgets[0];
        assert_eq!(first.widget.id, 1);
        assert_eq!(first.widget.computed.len(), 1);
        assert_eq!(first.widget.elements.len(), 1);
        assert_eq!(first.placement.monitor, 1);
        assert_eq!(first.placement.scale, 1.25);
        assert_eq!(first.opacity, 0.7);
        let minimal = &c.overlays.widgets[1];
        assert_eq!(minimal.widget.id, 2);
        assert_eq!(minimal.opacity, 0.85);
        assert_eq!(minimal.placement, Placement::default());

        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[[overlays.widgets]]"), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn save_widget_placement_changes_only_that_widget() {
        let path = std::env::temp_dir().join(format!(
            "tl-overlay-widget-place-{}.toml",
            std::process::id()
        ));
        let mut c: Config = toml::from_str(TWO_WIDGETS).unwrap();
        c.capture.zstd_level = 4;
        c.save(&path).unwrap();
        let before = Config::load(&path).unwrap();
        let placement = Placement {
            monitor: 2,
            x: 0.3,
            y: 0.4,
            scale: 2.0,
        };
        save_widget_placement(&path, WidgetId::Custom(2), placement).unwrap();
        let back = Config::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.capture.zstd_level, 4);
        assert_eq!(back.overlays.delta, before.overlays.delta);
        assert_eq!(back.overlays.widgets[0], before.overlays.widgets[0]);
        assert_eq!(back.overlays.widgets[1].placement, placement);
        assert_eq!(
            back.overlays.widgets[1].widget,
            before.overlays.widgets[1].widget
        );
        assert_eq!(
            back.overlays.widgets[1].opacity,
            before.overlays.widgets[1].opacity
        );
    }

    #[test]
    fn save_widget_placement_for_missing_id_is_a_no_op() {
        let path = std::env::temp_dir().join(format!(
            "tl-overlay-widget-missing-{}.toml",
            std::process::id()
        ));
        let mut c: Config = toml::from_str(TWO_WIDGETS).unwrap();
        c.capture.zstd_level = 3;
        c.save(&path).unwrap();
        let before = Config::load(&path).unwrap();
        save_widget_placement(&path, WidgetId::Custom(99), Placement::default()).unwrap();
        let back = Config::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back, before);
    }

    #[test]
    fn any_enabled_counts_widgets() {
        let mut o = OverlaysSection::default();
        assert!(!o.any_enabled());
        o.widgets.push(CustomWidgetConfig {
            widget: tl_widgets::Widget {
                id: 1,
                enabled: true,
                ..tl_widgets::Widget::default()
            },
            ..CustomWidgetConfig::default()
        });
        assert!(o.any_enabled());
        o.widgets[0].widget.enabled = false;
        assert!(!o.any_enabled());
    }

    #[test]
    fn next_widget_id_and_lookup() {
        let mut o = OverlaysSection::default();
        assert_eq!(o.next_widget_id(), 1);
        for id in [3, 7] {
            o.widgets.push(CustomWidgetConfig {
                widget: tl_widgets::Widget {
                    id,
                    ..tl_widgets::Widget::default()
                },
                ..CustomWidgetConfig::default()
            });
        }
        assert_eq!(o.next_widget_id(), 8);
        assert_eq!(o.widget(3).map(|w| w.widget.id), Some(3));
        assert!(o.widget(4).is_none());
        assert!(o.placement(WidgetId::Custom(4)).is_none());
        assert!(o.placement(WidgetId::Delta).is_some());
        assert!(o.opacity_mut(WidgetId::Custom(7)).is_some());
    }

    #[test]
    fn custom_widget_values_are_clamped() {
        let mut w = CustomWidgetConfig::default();
        w.widget.size = tl_widgets::Size { w: 1.0, h: 9000.0 };
        w.widget.redraw_hz = 60;
        w.widget.radius = -4.0;
        w.opacity = 0.0;
        w.placement.x = 3.0;
        w.placement.scale = f32::NAN;
        let c = w.clamped();
        assert_eq!(c.widget.size.w, 10.0);
        assert_eq!(c.widget.size.h, 2000.0);
        assert_eq!(c.widget.redraw_hz, 30);
        assert_eq!(c.widget.radius, 0.0);
        assert_eq!(c.opacity, 0.2);
        assert_eq!(c.placement.x, 1.0);
        assert_eq!(c.placement.scale, 1.0);

        let o = OverlaysSection {
            delta: DeltaOverlay {
                opacity: 9.0,
                ..DeltaOverlay::default()
            },
            widgets: vec![w],
            ..OverlaysSection::default()
        }
        .clamped();
        assert_eq!(o.delta.opacity, 1.0);
        assert_eq!(o.widgets[0].widget.redraw_hz, 30);
    }

    #[test]
    fn custom_widget_size_in_pixels() {
        let w = CustomWidgetConfig {
            widget: tl_widgets::Widget {
                size: tl_widgets::Size { w: 200.0, h: 50.0 },
                ..tl_widgets::Widget::default()
            },
            placement: Placement {
                scale: 1.5,
                ..Placement::default()
            },
            ..CustomWidgetConfig::default()
        };
        assert_eq!(w.size_px(96), (300, 75));
        assert_eq!(w.size_px(192), (600, 150));
    }
}
