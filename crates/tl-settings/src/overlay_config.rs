//! `[overlays.*]` in `config.toml`: settings of the in-game overlays, shared
//! by the overlay program (`tl-overlay`), the logger (starts it) and the
//! viewer (edits them).

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use tl_widgets::delta::DeltaLook;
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
            WidgetId::Custom(n) => self.widget_mut(n).map(|w| &mut w.placement),
        }
    }

    /// Mutable opacity of an overlay, if it exists.
    pub fn opacity_mut(&mut self, id: WidgetId) -> Option<&mut f32> {
        match id {
            WidgetId::Delta => Some(&mut self.delta.opacity),
            WidgetId::Custom(n) => self.widget_mut(n).map(|w| &mut w.opacity),
        }
    }

    /// The custom widget with this id, for changing it.
    fn widget_mut(&mut self, id: u32) -> Option<&mut CustomWidgetConfig> {
        self.widgets.iter_mut().find(|w| w.widget.id == id)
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
        let mut widget = self.widget.clone();
        widget.size.w = clamp_or(widget.size.w, WIDGET_SIZE_RANGE, d.widget.size.w);
        widget.size.h = clamp_or(widget.size.h, WIDGET_SIZE_RANGE, d.widget.size.h);
        widget.redraw_hz = clamp_or(widget.redraw_hz, WIDGET_HZ_RANGE, d.widget.redraw_hz);
        widget.radius = clamp_or(widget.radius, WIDGET_RADIUS_RANGE, d.widget.radius);
        Self {
            widget,
            placement: self.placement.clamped(),
            opacity: clamp_or(self.opacity, OPACITY_RANGE, d.opacity),
        }
    }
}

/// What the delta is measured against (the same type as the source shown
/// with the reference time in the widget).
pub use tl_widgets::delta::RefSource as ReferenceMode;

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
    /// The placement with `x`, `y` and `scale` in their allowed ranges.
    /// Other keys stay as they are.
    pub fn clamped(&self) -> Self {
        let p = Self::default();
        Self {
            x: clamp_or(self.x, 0.0..=1.0, p.x),
            y: clamp_or(self.y, 0.0..=1.0, p.y),
            scale: clamp_or(self.scale, SCALE_RANGE, p.scale),
            ..*self
        }
    }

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
    /// What the widget shows. Keys stay at the top level of `[overlays.delta]`.
    #[serde(flatten)]
    pub look: DeltaLook,
    /// Keys stay at the top level of `[overlays.delta]`.
    #[serde(flatten)]
    pub placement: Placement,
    pub opacity: f32,
    /// Game ids the delta is shown for. Empty: every game.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub games: Vec<String>,
}

impl Default for DeltaOverlay {
    fn default() -> Self {
        Self {
            enabled: false,
            reference: ReferenceMode::Session,
            reference_file: None,
            look: DeltaLook::default(),
            placement: Placement::default(),
            opacity: 0.85,
            games: Vec::new(),
        }
    }
}

/// Layout of the delta overlay in design units (pixels at 100 % scale on a
/// 96 DPI monitor). Shared by the overlay and the viewer's placement preview.
///
/// The constants live in `tl-widgets`, next to the drawing.
pub use tl_widgets::delta::layout as delta_layout;

impl DeltaOverlay {
    /// Whether the delta is shown for this game id.
    pub fn shows_for(&self, game: &str) -> bool {
        self.games.is_empty() || self.games.iter().any(|g| g == game)
    }

    /// Size of the overlay in design units ([`delta_layout`]).
    pub fn size_units(&self) -> (f32, f32) {
        self.look.size_units()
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
        Self {
            look: DeltaLook {
                bar_range_s: clamp_or(self.look.bar_range_s, BAR_RANGE_S, d.look.bar_range_s),
                ..self.look
            },
            placement: self.placement.clamped(),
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
mod tests;
