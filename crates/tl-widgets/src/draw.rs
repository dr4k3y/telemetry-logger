//! Drawing output and the value lookup the builder reads from.

use crate::color::Rgba;
use crate::source::Source;
use crate::widget::Align;

/// Rectangle in pixels of the finished widget.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PxRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One drawing step. Coordinates are pixels of the finished widget.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    Rect {
        r: PxRect,
        color: Rgba,
        radius: f32,
    },
    Text {
        r: PxRect,
        text: String,
        px: f32,
        bold: bool,
        color: Rgba,
        align: Align,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        color: Rgba,
        width: f32,
    },
    Circle {
        c: (f32, f32),
        radius: f32,
        color: Rgba,
    },
}

/// Everything needed to paint one widget frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayList {
    pub width: i32,
    pub height: i32,
    pub ops: Vec<DrawOp>,
}

/// Current and past values of sources.
pub trait Values {
    /// Current value, `None` when the source has no data.
    fn get(&self, s: &Source) -> Option<f32>;
    /// Past values, oldest first. Empty when there is no history.
    fn history(&self, s: &Source) -> &[f32];
}
