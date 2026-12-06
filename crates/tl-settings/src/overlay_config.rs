//! `[overlays.*]` in `config.toml`: settings of the in-game overlays, shared
//! by the overlay program (`tl-overlay`), the logger (starts it) and the
//! viewer (edits them).

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use tl_widgets::{ElementKind, Widget};

use crate::Config;

mod placement;

pub use placement::{Area, fractions, place, size_px, unit_px};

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
/// How far a duplicated widget is moved, as a fraction of the room left.
const DUPLICATE_NUDGE: f64 = 0.05;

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

    /// A free id for a new custom widget: free in this list and in the
    /// settings file at `settings_path` (which may have widgets the list
    /// does not, e.g. from the overlay editor). A file that cannot be read
    /// counts as having none.
    pub fn next_free_widget_id(&self, settings_path: &Path) -> u32 {
        let in_file = Config::load(settings_path)
            .map(|c| c.overlays.next_widget_id())
            .unwrap_or(1);
        self.next_widget_id().max(in_file)
    }

    /// The custom widget with this id, if any.
    pub fn widget(&self, id: u32) -> Option<&CustomWidgetConfig> {
        self.widgets.iter().find(|w| w.widget.id == id)
    }

    /// Put `widget` into the list and return its id.
    ///
    /// When the list has a widget with the same id, only its widget part is
    /// replaced: placement, opacity and the enabled switch (set in the
    /// Overlays tab) stay. Otherwise the widget is added with the default
    /// placement and opacity. The widget keeps its id; the caller chose a
    /// free one. Threshold lists are sorted (see [`normalise`]).
    pub fn merge_widget(&mut self, widget: &Widget) -> u32 {
        let mut w = widget.clone();
        normalise(&mut w);
        if let Some(slot) = self.widgets.iter_mut().find(|c| c.widget.id == w.id) {
            w.enabled = slot.widget.enabled;
            slot.widget = w;
            return slot.widget.id;
        }
        let id = w.id;
        self.widgets.push(CustomWidgetConfig {
            widget: w,
            ..CustomWidgetConfig::default()
        });
        id
    }

    /// Update widget `id` from `file` (the settings as saved on disk). A
    /// widget this list has keeps its enabled switch, placement and opacity
    /// and gets the file's widget part; one it does not have is added as the
    /// file has it. A widget the file does not have changes nothing.
    pub fn merge_reloaded(&mut self, file: &OverlaysSection, id: u32) {
        let Some(stored) = file.widget(id) else {
            return;
        };
        match self.widgets.iter_mut().find(|c| c.widget.id == id) {
            Some(mine) => {
                let enabled = mine.widget.enabled;
                mine.widget = stored.widget.clone();
                mine.widget.enabled = enabled;
            }
            None => self.widgets.push(stored.clone()),
        }
    }

    /// Adds `widget` as a new custom widget: enabled, with the default place
    /// and opacity. Its id is the next free one, but at least `min_id`.
    /// Returns it.
    pub fn add_widget(&mut self, mut widget: Widget, min_id: u32) -> u32 {
        let id = self.next_widget_id().max(min_id);
        widget.id = id;
        widget.enabled = true;
        self.widgets.push(CustomWidgetConfig {
            widget,
            ..CustomWidgetConfig::default()
        });
        id
    }

    /// Adds a copy of the custom widget `id` right after it, with a new id,
    /// the name plus " (copy)" and a position moved a little so it does not
    /// hide the original. Returns the new id.
    pub fn duplicate_widget(&mut self, id: u32) -> Option<u32> {
        let index = self.widgets.iter().position(|w| w.widget.id == id)?;
        let new_id = self.next_widget_id();
        let mut copy = self.widgets[index].clone();
        copy.widget.id = new_id;
        copy.widget.name = format!("{} (copy)", copy.widget.name.trim());
        let nudge = |v: f64| {
            if v + DUPLICATE_NUDGE <= 1.0 {
                v + DUPLICATE_NUDGE
            } else {
                (v - DUPLICATE_NUDGE).max(0.0)
            }
        };
        copy.placement.x = nudge(copy.placement.x);
        copy.placement.y = nudge(copy.placement.y);
        self.widgets.insert(index + 1, copy);
        Some(new_id)
    }

    /// Removes the custom widget `id`. Returns whether it existed.
    pub fn delete_widget(&mut self, id: u32) -> bool {
        let before = self.widgets.len();
        self.widgets.retain(|w| w.widget.id != id);
        self.widgets.len() != before
    }

    /// Takes the placements of `saved` (read from the settings file while the
    /// overlays were dragged into place) into this list, matching widgets by
    /// id. Everything else stays as it is; widgets that are not in `saved`
    /// keep their placement.
    pub fn apply_saved_placements(&mut self, saved: &OverlaysSection) {
        self.delta.placement = saved.delta.placement;
        for w in &mut self.widgets {
            if let Some(s) = saved.widget(w.widget.id) {
                w.placement = s.placement;
            }
        }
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

/// Tidies `w` before it is recorded or saved: threshold lists sorted by
/// value (the builder expects them sorted).
pub fn normalise(w: &mut Widget) {
    for e in &mut w.elements {
        if let ElementKind::Value { thresholds, .. } | ElementKind::Bar { thresholds, .. } =
            &mut e.kind
        {
            thresholds.sort_by(|a, b| a.at.total_cmp(&b.at));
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

impl Placement {
    /// The index of the monitor to show on, of `count` connected: the chosen
    /// one if it is connected, else the first (what the overlay does).
    pub fn monitor_index(&self, count: usize) -> usize {
        if self.monitor < count {
            self.monitor
        } else {
            0
        }
    }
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

/// Store a new position and size of the delta overlay in the settings file,
/// changing nothing else (the viewer may have saved other settings).
pub fn save_delta_placement(path: &Path, placement: Placement) -> Result<()> {
    save_widget_placement(path, WidgetId::Delta, placement)
}

/// Store `widget` in the settings file `path` (see
/// [`OverlaysSection::merge_widget`]) and return its id. Other settings in
/// the file stay as they are.
pub fn save_widget(path: &Path, widget: &Widget) -> Result<u32> {
    let mut id = widget.id;
    Config::edit(path, |c| id = c.overlays.merge_widget(widget))?;
    Ok(id)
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

    fn custom(id: u32, name: &str) -> CustomWidgetConfig {
        let mut c = CustomWidgetConfig::default();
        c.widget.id = id;
        c.widget.name = name.into();
        c
    }

    fn section(ids: &[u32]) -> OverlaysSection {
        OverlaysSection {
            widgets: ids.iter().map(|&i| custom(i, &format!("W{i}"))).collect(),
            ..Default::default()
        }
    }

    /// A widget with a placement and opacity that differ from the defaults.
    fn stored(id: u32, name: &str) -> CustomWidgetConfig {
        CustomWidgetConfig {
            placement: Placement {
                monitor: 1,
                x: 0.25,
                y: 0.75,
                scale: 1.5,
            },
            opacity: 0.4,
            ..custom(id, name)
        }
    }

    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tl-overlay-config-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("config.toml")
    }

    #[test]
    fn disconnected_monitor_falls_back_to_the_first() {
        let on = |monitor| Placement {
            monitor,
            ..Placement::default()
        };
        assert_eq!(on(0).monitor_index(2), 0);
        assert_eq!(on(1).monitor_index(2), 1);
        assert_eq!(on(2).monitor_index(2), 0);
        assert_eq!(on(0).monitor_index(0), 0);
    }

    #[test]
    fn merging_a_new_widget_adds_it_with_default_placement() {
        let mut o = OverlaysSection::default();
        o.widgets.push(stored(3, "A"));
        let w = Widget {
            id: 4,
            name: "New".into(),
            ..Widget::default()
        };
        assert_eq!(o.merge_widget(&w), 4);
        assert_eq!(o.widgets.len(), 2);
        let added = o.widget(4).expect("added");
        assert_eq!(added.widget.name, "New");
        assert_eq!(added.placement, Placement::default());
        assert_eq!(added.opacity, CustomWidgetConfig::default().opacity);
        assert_eq!(o.widgets[0], stored(3, "A"));
    }

    #[test]
    fn merging_an_existing_widget_keeps_placement_opacity_and_switch() {
        let mut o = OverlaysSection::default();
        o.widgets.push(stored(2, "Old"));
        o.widgets.push(stored(5, "Other"));
        o.widgets[0].widget.enabled = false;
        let w = Widget {
            id: 2,
            name: "Renamed".into(),
            radius: 12.0,
            enabled: true,
            ..Widget::default()
        };
        assert_eq!(o.merge_widget(&w), 2);
        assert_eq!(o.widgets.len(), 2);
        let c = &o.widgets[0];
        assert_eq!(c.widget.name, "Renamed");
        assert_eq!(c.widget.radius, 12.0);
        assert!(!c.widget.enabled, "the Overlays tab decides this");
        assert_eq!(c.placement, stored(2, "").placement);
        assert_eq!(c.opacity, 0.4);
        assert_eq!(o.widgets[1], stored(5, "Other"));
    }

    #[test]
    fn merging_a_widget_that_was_deleted_adds_it_again() {
        let mut o = section(&[2]);
        let w = Widget {
            id: 9,
            ..Widget::default()
        };
        assert_eq!(o.merge_widget(&w), 9);
        assert_eq!(o.widgets.len(), 2);
        assert!(o.widget(9).is_some());
    }

    #[test]
    fn reload_replaces_only_the_widget_part() {
        let mut a = custom(1, "Draft one");
        a.widget.enabled = false;
        a.placement.x = 0.2;
        a.opacity = 0.3;
        let mut draft = OverlaysSection {
            widgets: vec![a, custom(2, "Draft two (unsaved edit)")],
            ..Default::default()
        };
        let before_two = draft.widgets[1].clone();
        let mut saved = custom(1, "Saved by the editor");
        saved.widget.enabled = true;
        saved.placement.x = 0.5;
        let file = OverlaysSection {
            widgets: vec![saved],
            ..Default::default()
        };
        draft.merge_reloaded(&file, 1);
        assert_eq!(draft.widgets[0].widget.name, "Saved by the editor");
        assert!(!draft.widgets[0].widget.enabled, "the draft's switch stays");
        assert_eq!(draft.widgets[0].placement.x, 0.2);
        assert_eq!(draft.widgets[0].opacity, 0.3);
        assert_eq!(draft.widgets[1], before_two);
    }

    #[test]
    fn reload_adds_a_widget_the_draft_does_not_have() {
        let mut draft = section(&[1]);
        let file = section(&[1, 4]);
        draft.merge_reloaded(&file, 4);
        assert_eq!(draft.widgets.len(), 2);
        assert_eq!(draft.widgets[1], file.widgets[1]);
    }

    #[test]
    fn reload_ignores_a_widget_the_file_does_not_have() {
        let mut draft = section(&[1]);
        let before = draft.clone();
        draft.merge_reloaded(&OverlaysSection::default(), 1);
        draft.merge_reloaded(&section(&[2]), 7);
        assert_eq!(draft, before);
    }

    #[test]
    fn added_widget_is_enabled_with_a_fresh_id_and_default_place() {
        let mut o = section(&[1, 5]);
        let w = Widget {
            id: 1,
            name: "Pedals".into(),
            enabled: false,
            ..Widget::default()
        };
        assert_eq!(o.add_widget(w, 2), 6);
        let added = o.widget(6).unwrap();
        assert_eq!(added.widget.name, "Pedals");
        assert!(added.widget.enabled);
        assert_eq!(added.placement, Placement::default());
        assert_eq!(added.opacity, CustomWidgetConfig::default().opacity);
        // The minimum id wins when it is higher.
        assert_eq!(o.add_widget(Widget::default(), 9), 9);
    }

    #[test]
    fn added_widgets_get_unique_ids() {
        let mut o = section(&[2]);
        let ids: Vec<u32> = (0..4).map(|_| o.add_widget(Widget::default(), 1)).collect();
        assert_eq!(ids, [3, 4, 5, 6]);
    }

    #[test]
    fn next_free_id_looks_at_the_list_and_the_file() {
        let path = temp_file("next-id");
        // No file: the list decides.
        assert_eq!(section(&[1, 3]).next_free_widget_id(&path), 4);
        assert_eq!(section(&[]).next_free_widget_id(&path), 1);
        // The file has a higher id than the list.
        let c = Config {
            overlays: section(&[1, 7]),
            ..Config::default()
        };
        c.save(&path).expect("save");
        assert_eq!(section(&[1, 3]).next_free_widget_id(&path), 8);
        // The list has the higher one.
        assert_eq!(section(&[12]).next_free_widget_id(&path), 13);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn duplicate_gets_a_new_id_name_and_place() {
        let mut o = section(&[1, 4]);
        o.widgets[0].placement.x = 0.5;
        o.widgets[0].placement.y = 1.0;
        let new = o.duplicate_widget(1).unwrap();
        assert_eq!(new, 5);
        // Right after the original.
        let ids: Vec<u32> = o.widgets.iter().map(|w| w.widget.id).collect();
        assert_eq!(ids, [1, 5, 4]);
        let copy = o.widget(5).unwrap();
        assert_eq!(copy.widget.name, "W1 (copy)");
        assert!((copy.placement.x - 0.55).abs() < 1e-9);
        // At the far edge it moves back, not out.
        assert!((copy.placement.y - 0.95).abs() < 1e-9);
        // The original is untouched; a second copy gets yet another id.
        assert_eq!(o.widget(1).unwrap().placement.x, 0.5);
        assert_eq!(o.duplicate_widget(1), Some(6));
        assert_eq!(o.duplicate_widget(99), None);
    }

    #[test]
    fn delete_removes_only_that_widget() {
        let mut o = section(&[1, 2]);
        assert!(o.delete_widget(1));
        assert!(!o.delete_widget(1));
        assert_eq!(o.widgets.len(), 1);
        assert_eq!(o.widgets[0].widget.id, 2);
    }

    #[test]
    fn saved_placements_are_applied_by_id() {
        let mut draft = section(&[1, 2, 7]);
        draft.widgets[0].widget.name = "draft name".into();
        draft.widgets[0].opacity = 0.3;
        let mut saved = section(&[2, 1]);
        saved.delta.placement.x = 0.9;
        saved.widgets[0].placement.x = 0.1;
        saved.widgets[1].placement.y = 0.7;
        saved.widgets[1].widget.name = "saved name".into();
        draft.apply_saved_placements(&saved);
        assert_eq!(draft.delta.placement.x, 0.9);
        assert_eq!(draft.widget(2).unwrap().placement.x, 0.1);
        assert_eq!(draft.widget(1).unwrap().placement.y, 0.7);
        // Nothing but placements is taken; unknown widgets stay as they are.
        assert_eq!(draft.widget(1).unwrap().widget.name, "draft name");
        assert_eq!(draft.widget(1).unwrap().opacity, 0.3);
        assert_eq!(draft.widget(7).unwrap().placement, Placement::default());
    }

    #[test]
    fn saving_adds_then_replaces_a_widget_in_the_file() {
        let path = temp_file("save-widget");
        let mut c = Config::default();
        c.overlays.delta.enabled = true;
        c.save(&path).expect("save");

        let mut w = Widget {
            id: 4,
            name: "First".into(),
            ..Widget::default()
        };
        assert_eq!(save_widget(&path, &w).expect("write"), 4);
        // Placement set in the Overlays tab in the meantime.
        Config::edit(&path, |c| {
            c.overlays.widgets[0].placement = Placement {
                x: 0.3,
                ..Placement::default()
            };
            c.overlays.widgets[0].opacity = 0.5;
        })
        .expect("edit");
        w.name = "Second".into();
        assert_eq!(save_widget(&path, &w).expect("write"), 4);

        let c = Config::load(&path).expect("load");
        assert!(c.overlays.delta.enabled, "other settings stay");
        assert_eq!(c.overlays.widgets.len(), 1);
        let stored = &c.overlays.widgets[0];
        assert_eq!(stored.widget.name, "Second");
        assert_eq!(stored.placement.x, 0.3);
        assert_eq!(stored.opacity, 0.5);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }
}
