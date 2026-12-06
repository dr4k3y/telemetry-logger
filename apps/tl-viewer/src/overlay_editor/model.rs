//! Changes to the edited widget that do not need the user interface: new
//! elements, tidying before a step is recorded, and saving into the
//! settings.

use tl_analysis::CommonChannel;
pub use tl_settings::overlay_config::normalise;
use tl_widgets::{
    Align, CompileError, Element, ElementKind, Format, GraphLine, Orientation, Rgb, Source, Widget,
};

use super::geometry::free_spot;

const GREEN: Rgb = Rgb(0x30, 0xd0, 0x40);
const YELLOW: Rgb = Rgb(0xff, 0xd0, 0x20);
const RED: Rgb = Rgb(0xff, 0x30, 0x30);
const DARK: Rgb = Rgb(0x30, 0x30, 0x30);

/// Kinds of element the palette adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    Label,
    Value,
    Bar,
    Graph,
    ShiftLights,
    SteeringWheel,
}

impl NewKind {
    pub const ALL: [NewKind; 6] = [
        Self::Label,
        Self::Value,
        Self::Bar,
        Self::Graph,
        Self::ShiftLights,
        Self::SteeringWheel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Label => "Label",
            Self::Value => "Value",
            Self::Bar => "Bar",
            Self::Graph => "Graph",
            Self::ShiftLights => "Shift lights",
            Self::SteeringWheel => "Steering wheel",
        }
    }

    /// Default size in design units.
    fn size(self) -> (f32, f32) {
        match self {
            Self::Label => (60.0, 20.0),
            Self::Value => (80.0, 32.0),
            Self::Bar => (120.0, 14.0),
            Self::Graph => (160.0, 60.0),
            Self::ShiftLights => (160.0, 16.0),
            Self::SteeringWheel => (100.0, 100.0),
        }
    }

    /// The element with its default settings.
    fn kind(self) -> ElementKind {
        let common = Source::Common;
        match self {
            Self::Label => ElementKind::Label {
                text: "Label".into(),
                px: 14.0,
                bold: false,
                color: Rgb::WHITE,
                align: Align::Left,
            },
            Self::Value => ElementKind::Value {
                source: common(CommonChannel::Speed),
                format: Format::default(),
                px: 24.0,
                bold: true,
                align: Align::Center,
                color: Rgb::WHITE,
                thresholds: Vec::new(),
            },
            Self::Bar => ElementKind::Bar {
                source: common(CommonChannel::Throttle),
                min: 0.0,
                max: 100.0,
                orientation: Orientation::Horizontal,
                color: GREEN,
                background: DARK,
                thresholds: Vec::new(),
            },
            Self::Graph => ElementKind::Graph {
                sources: vec![
                    GraphLine {
                        source: common(CommonChannel::Throttle),
                        color: GREEN,
                        width: 1.5,
                    },
                    GraphLine {
                        source: common(CommonChannel::Brake),
                        color: RED,
                        width: 1.5,
                    },
                ],
                seconds: 10.0,
                min: 0.0,
                max: 100.0,
                grid: true,
            },
            Self::ShiftLights => ElementKind::ShiftLights {
                source: common(CommonChannel::Rpm),
                max_source: Some(common(CommonChannel::MaxRpm)),
                count: 10,
                first_pct: 70.0,
                last_pct: 95.0,
                flash_pct: 98.0,
                colors: vec![GREEN, YELLOW, RED],
                off: DARK,
            },
            Self::SteeringWheel => ElementKind::SteeringWheel {
                source: common(CommonChannel::Steering),
                lock_source: Some(common(CommonChannel::SteeringLock)),
                lock_deg: 540.0,
                color: Rgb::WHITE,
                marker: Rgb(0xff, 0x60, 0x20),
                rim_width: 4.0,
            },
        }
    }
}

/// A new element of `kind` at a free spot of `w`.
pub fn new_element(kind: NewKind, w: &Widget) -> Element {
    let others: Vec<_> = w.elements.iter().map(|e| e.rect).collect();
    Element {
        rect: free_spot(kind.size(), &others, w.size),
        kind: kind.kind(),
    }
}

/// A copy of element `i` of `w` at a free spot.
pub fn duplicate(w: &Widget, i: usize) -> Option<Element> {
    let e = w.elements.get(i)?;
    let others: Vec<_> = w.elements.iter().map(|e| e.rect).collect();
    let rect = free_spot((e.rect.w, e.rect.h), &others, w.size);
    Some(Element {
        rect,
        kind: e.kind.clone(),
    })
}

/// A new, empty widget.
pub fn new_widget() -> Widget {
    Widget {
        name: "New widget".into(),
        ..Widget::default()
    }
}

/// Name of an element's kind.
pub fn kind_name(k: &ElementKind) -> &'static str {
    match k {
        ElementKind::Label { .. } => "Label",
        ElementKind::Value { .. } => "Value",
        ElementKind::Bar { .. } => "Bar",
        ElementKind::Graph { .. } => "Graph",
        ElementKind::ShiftLights { .. } => "Shift lights",
        ElementKind::SteeringWheel { .. } => "Steering wheel",
    }
}

/// Short name of a source for lists.
pub fn source_short(s: &Source) -> String {
    match s {
        Source::Common(c) => c.key().to_string(),
        Source::Channel { name, .. } => name.clone(),
        Source::Computed(n) => n.clone(),
        Source::Timing(t) => t.key().to_string(),
    }
}

/// One line describing an element in the element list.
pub fn summary(e: &Element) -> String {
    let detail = match &e.kind {
        ElementKind::Label { text, .. } => format!("\"{text}\""),
        ElementKind::Value { source, .. }
        | ElementKind::Bar { source, .. }
        | ElementKind::ShiftLights { source, .. }
        | ElementKind::SteeringWheel { source, .. } => source_short(source),
        ElementKind::Graph { sources, .. } => match sources.as_slice() {
            [one] => source_short(&one.source),
            lines => format!("{} lines", lines.len()),
        },
    };
    format!("{}: {detail}", kind_name(&e.kind))
}

/// Why `w` cannot be saved, if it cannot.
pub fn save_problem(w: &Widget, errors: &[CompileError]) -> Option<String> {
    if w.name.trim().is_empty() {
        return Some("Give the widget a name before saving.".into());
    }
    let first = errors.first()?;
    let more = match errors.len() {
        1 => String::new(),
        n => format!(" (and {} more)", n - 1),
    };
    Some(format!(
        "Fix the computed channels before saving: {first}{more}."
    ))
}

#[cfg(test)]
mod tests {
    use tl_settings::overlay_config::OverlaysSection;
    use tl_widgets::{Threshold, URect};

    use super::*;

    #[test]
    fn saving_sorts_the_thresholds() {
        let mut o = OverlaysSection::default();
        let mut w = new_widget();
        w.id = 1;
        let mut e = new_element(NewKind::Bar, &w);
        if let ElementKind::Bar { thresholds, .. } = &mut e.kind {
            let t = |at| Threshold {
                at,
                color: Rgb::WHITE,
            };
            *thresholds = vec![t(9.0), t(1.0)];
        }
        w.elements.push(e);
        o.merge_widget(&w);
        let ElementKind::Bar { thresholds, .. } = &o.widgets[0].widget.elements[0].kind else {
            unreachable!()
        };
        assert!(thresholds[0].at < thresholds[1].at);
    }

    #[test]
    fn new_elements_do_not_overlap() {
        let mut w = new_widget();
        for k in NewKind::ALL {
            let e = new_element(k, &w);
            w.elements.push(e);
        }
        let first = w.elements[0].rect;
        assert_eq!((first.x, first.y), (0.0, 0.0));
        let second = w.elements[1].rect;
        assert_eq!((second.x, second.y), (60.0, 0.0));
        for e in &w.elements {
            assert!(e.rect.x + e.rect.w <= w.size.w && e.rect.y + e.rect.h <= w.size.h);
        }
        let copy = duplicate(&w, 0).expect("element 0");
        assert_eq!(copy.kind, w.elements[0].kind);
        assert_ne!(copy.rect, w.elements[0].rect);
        assert!(duplicate(&w, 99).is_none());
    }

    #[test]
    fn thresholds_are_sorted() {
        let t = |at| Threshold {
            at,
            color: Rgb::WHITE,
        };
        let mut w = new_widget();
        w.elements.push(Element {
            rect: URect::default(),
            kind: ElementKind::Bar {
                source: Source::Common(CommonChannel::Rpm),
                min: 0.0,
                max: 1.0,
                orientation: Orientation::Horizontal,
                color: Rgb::WHITE,
                background: Rgb::BLACK,
                thresholds: vec![t(50.0), t(10.0), t(30.0)],
            },
        });
        normalise(&mut w);
        let ElementKind::Bar { thresholds, .. } = &w.elements[0].kind else {
            unreachable!()
        };
        let at: Vec<f32> = thresholds.iter().map(|t| t.at).collect();
        assert_eq!(at, [10.0, 30.0, 50.0]);
    }

    #[test]
    fn saving_is_blocked_by_errors_and_an_empty_name() {
        let w = new_widget();
        assert_eq!(save_problem(&w, &[]), None);
        let unnamed = Widget {
            name: " ".into(),
            ..new_widget()
        };
        assert!(save_problem(&unnamed, &[]).is_some());
        let err = CompileError {
            channel: "x".into(),
            column: Some(2),
            message: "bad".into(),
        };
        let msg = save_problem(&w, &[err.clone(), err]).expect("blocked");
        assert!(msg.contains("x: at character 3: bad"), "{msg}");
        assert!(msg.contains("1 more"), "{msg}");
    }
}
