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

/// Every overlay has its own section; new overlays add a field here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaysSection {
    /// Time delta against the fastest known run (`[overlays.delta]`).
    pub delta: DeltaOverlay,
}

impl OverlaysSection {
    /// Whether any overlay is switched on (the logger then starts `tl-overlay`).
    pub fn any_enabled(&self) -> bool {
        self.delta.enabled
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
        self.placement.scale * dpi as f32 / 96.0
    }

    /// Size in pixels on a monitor with `dpi`.
    pub fn size_px(&self, dpi: u32) -> (i32, i32) {
        let (uw, uh) = self.size_units();
        let unit = self.unit_px(dpi);
        ((uw * unit).round() as i32, (uh * unit).round() as i32)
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
    Config::edit(path, |c| c.overlays.delta.placement = placement)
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
}
