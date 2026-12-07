//! Data colours shared by the viewer and the in-game overlay.
//!
//! These colours carry meaning (a run, a gain, a loss, the best time), so
//! both apps take them from here and they stay equal. Chrome colours (panels,
//! buttons, accents of the viewer window) live in the viewer's `theme.rs`.

use crate::Rgb;

/// Colours of the runs in the viewer, in the order they are given out.
pub const RUN_COLORS: [Rgb; 6] = [
    Rgb(0x4e, 0xa1, 0xff),
    Rgb(0xff, 0x8c, 0x1a),
    Rgb(0x3c, 0xc8, 0x6e),
    Rgb(0xe8, 0x4a, 0x5f),
    Rgb(0xb0, 0x7c, 0xf0),
    Rgb(0xd8, 0xc8, 0x3a),
];

/// Time or speed gained against the reference.
pub const GAIN: Rgb = Rgb(0x3c, 0xc8, 0x6e);
/// Time or speed lost against the reference.
pub const LOSS: Rgb = Rgb(0xe8, 0x4a, 0x5f);
/// A new best time.
pub const BEST: Rgb = Rgb(0xc0, 0x6c, 0xff);
/// The fastest finished run (the same colour as [`BEST`]).
pub const FASTEST: Rgb = BEST;
/// Name colour of runs that did not reach the finish line.
pub const UNFINISHED: Rgb = Rgb(0xf0, 0x5a, 0x5a);

/// Background of the overlay widgets (given an alpha by the widget).
pub const BACKGROUND: Rgb = Rgb(0x14, 0x16, 0x1a);
/// Main text of the overlay widgets.
pub const TEXT: Rgb = Rgb(0xf0, 0xf0, 0xf0);
/// Labels and secondary text of the overlay widgets.
pub const DIM: Rgb = Rgb(0x9a, 0x9e, 0xa6);
/// Empty part of a bar or an unlit light.
pub const BAR_BACK: Rgb = Rgb(0x2a, 0x2d, 0x33);

#[cfg(test)]
mod tests {
    use super::*;

    /// The values the delta widget and the viewer used before the palette.
    #[test]
    fn values_are_unchanged() {
        assert_eq!(BACKGROUND, Rgb(0x14, 0x16, 0x1a));
        assert_eq!(TEXT, Rgb(0xf0, 0xf0, 0xf0));
        assert_eq!(DIM, Rgb(0x9a, 0x9e, 0xa6));
        assert_eq!(BAR_BACK, Rgb(0x2a, 0x2d, 0x33));
        assert_eq!(GAIN, Rgb(0x3c, 0xc8, 0x6e));
        assert_eq!(LOSS, Rgb(0xe8, 0x4a, 0x5f));
        assert_eq!(BEST, Rgb(0xc0, 0x6c, 0xff));
        assert_eq!(FASTEST, BEST);
        assert_eq!(UNFINISHED, Rgb(0xf0, 0x5a, 0x5a));
    }
}
