//! Game-neutral model of overlay widgets.
//!
//! A [`Widget`] is a set of positioned [`Element`]s (labels, values, bars,
//! graphs, shift lights) bound to [`Source`]s. The types here are plain data
//! with serde support, so `tl-overlay` (drawing), `tl-settings` (storage) and
//! `tl-viewer` (editing) share one model. Formulas of computed channels are
//! parsed and checked here ([`parse_formula`], [`Widget::compile`]), and
//! [`build`] turns a widget and current values into a [`DisplayList`];
//! executing it (GDI, egui) and Windows code live elsewhere.

mod build;
mod color;
mod compile;
pub mod delta;
mod draw;
pub mod eval;
mod expr;
mod format;
pub mod palette;
mod sample;
mod source;
mod templates;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;
mod widget;

pub use build::{EDIT_OUTLINE, GRID, build, build_into};
pub use color::{Rgb, Rgba};
pub use compile::{CompileError, CompiledWidget};
pub use draw::{DisplayList, DrawOp, PxRect, Values};
pub use expr::{BinOp, Expr, Func, MAX_DEPTH, MAX_NODES, ParseError, parse as parse_formula};
pub use format::{MISSING, format_delta, format_time, format_time_digits, format_value, quantise};
pub use sample::{SAMPLE_HZ, SAMPLE_MAX_RPM, SampleValues};
pub use source::{Source, TimingValue};
pub use templates::{TEMPLATES, Template, template_widget};
pub use widget::{
    Align, Computed, Element, ElementKind, Format, FormatStyle, GraphLine, Orientation, Size,
    Threshold, URect, Widget,
};

#[cfg(test)]
mod tests;
