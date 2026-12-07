//! Builders shared by the tests of this crate and of `tl-live`.

use tl_analysis::CommonChannel;

use crate::widget::{Align, Computed, Element, ElementKind, GraphLine, URect, Widget};
use crate::{Rgb, Source};

/// A common channel as a source.
pub fn com(c: CommonChannel) -> Source {
    Source::Common(c)
}

/// A graph element with one white line, range 0 to 100.
pub fn graph(source: Source, seconds: f32) -> Element {
    Element {
        rect: URect::default(),
        kind: ElementKind::Graph {
            sources: vec![GraphLine {
                source,
                color: Rgb::WHITE,
                width: 1.0,
            }],
            seconds,
            min: 0.0,
            max: 100.0,
            grid: false,
        },
    }
}

/// A value element with default format and no thresholds.
pub fn value(source: Source) -> Element {
    Element {
        rect: URect::default(),
        kind: ElementKind::Value {
            source,
            format: Default::default(),
            px: 16.0,
            bold: false,
            align: Align::default(),
            color: Rgb::WHITE,
            thresholds: Vec::new(),
        },
    }
}

/// A widget with computed channels given as (name, formula) pairs.
pub fn widget(computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
    Widget {
        computed: computed
            .iter()
            .map(|(n, f)| Computed {
                name: n.to_string(),
                formula: f.to_string(),
            })
            .collect(),
        elements,
        ..Widget::default()
    }
}
