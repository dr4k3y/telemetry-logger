//! Game-neutral model of overlay widgets.
//!
//! A [`Widget`] is a set of positioned [`Element`]s (labels, values, bars,
//! graphs, shift lights) bound to [`Source`]s. The types here are plain data
//! with serde support, so `tl-overlay` (drawing), `tl-settings` (storage) and
//! `tl-viewer` (editing) share one model. There is no parsing of formulas, no
//! rendering and no Windows code in this crate.

mod color;
mod draw;
mod source;
mod widget;

pub use color::{Rgb, Rgba};
pub use draw::{DisplayList, DrawOp, PxRect, Values};
pub use source::{Source, TimingValue};
pub use widget::{
    Align, Computed, Element, ElementKind, Format, FormatStyle, GraphLine, Orientation, Size,
    Threshold, URect, Widget,
};

#[cfg(test)]
mod tests;
