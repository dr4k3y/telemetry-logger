//! Overlay widgets. Each one turns what is known into a [`Frame`]-like
//! description (pure, compared to skip redrawing when nothing changed) and
//! paints it into a canvas of its own window. A new overlay is a new module
//! here plus its section in `tl_settings::overlay_config`.

pub mod delta;

use tl_win::overlay::Rgb;

/// Colours shared by the widgets.
pub const BACKGROUND: Rgb = Rgb(0x14, 0x16, 0x1a);
pub const TEXT: Rgb = Rgb(0xf0, 0xf0, 0xf0);
pub const DIM: Rgb = Rgb(0x9a, 0x9e, 0xa6);
pub const GAIN: Rgb = Rgb(0x3c, 0xc8, 0x6e);
pub const LOSS: Rgb = Rgb(0xe8, 0x4a, 0x5f);
pub const BEST: Rgb = Rgb(0xc0, 0x6c, 0xff);
pub const EDIT: Rgb = Rgb(0xff, 0xc8, 0x3a);

/// Format a time in seconds as `m:ss.fff` (`h:mm:ss.fff` from an hour).
pub fn format_time(s: f64) -> String {
    if !s.is_finite() || s < 0.0 {
        return "--:--.---".into();
    }
    let ms = (s * 1000.0).round() as u64;
    let (h, m, sec, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}.{ms:03}")
    } else {
        format!("{m}:{sec:02}.{ms:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(format_time(200.41), "3:20.410");
        assert_eq!(format_time(3723.5), "1:02:03.500");
        assert_eq!(format_time(f64::NAN), "--:--.---");
    }
}
