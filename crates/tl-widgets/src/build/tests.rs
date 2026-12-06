use std::collections::HashMap;

use tl_analysis::CommonChannel;

use super::*;
use crate::widget::{Format, FormatStyle, Size};

/// Values set by hand.
#[derive(Default)]
struct TestValues {
    now: HashMap<Source, f32>,
    past: HashMap<Source, Vec<f32>>,
}

impl TestValues {
    fn with(mut self, s: &Source, v: f32) -> Self {
        self.now.insert(s.clone(), v);
        self
    }
    fn with_history(mut self, s: &Source, v: &[f32]) -> Self {
        self.past.insert(s.clone(), v.to_vec());
        self
    }
}

impl Values for TestValues {
    fn get(&self, s: &Source) -> Option<f32> {
        self.now.get(s).copied()
    }
    fn history(&self, s: &Source) -> &[f32] {
        self.past.get(s).map_or(&[], Vec::as_slice)
    }
}

fn speed() -> Source {
    Source::Common(CommonChannel::Speed)
}
fn rpm() -> Source {
    Source::Common(CommonChannel::Rpm)
}
fn max_rpm() -> Source {
    Source::Common(CommonChannel::MaxRpm)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> PxRect {
    PxRect { x, y, w, h }
}

fn urect(x: f32, y: f32, w: f32, h: f32) -> URect {
    URect { x, y, w, h }
}

/// A 100 x 40 widget with one element.
fn widget(at: URect, kind: ElementKind) -> Widget {
    Widget {
        size: Size { w: 100.0, h: 40.0 },
        background: Rgba(1, 2, 3, 200),
        radius: 4.0,
        elements: vec![Element { rect: at, kind }],
        ..Widget::default()
    }
}

fn value_kind(format: Format, thresholds: Vec<Threshold>) -> ElementKind {
    ElementKind::Value {
        source: speed(),
        format,
        px: 20.0,
        bold: true,
        align: Align::Right,
        color: Rgb::WHITE,
        thresholds,
    }
}

fn bar_kind(orientation: Orientation, thresholds: Vec<Threshold>) -> ElementKind {
    ElementKind::Bar {
        source: speed(),
        min: 0.0,
        max: 200.0,
        orientation,
        color: Rgb(0, 200, 0),
        background: Rgb(40, 40, 40),
        thresholds,
    }
}

fn graph_kind(grid: bool) -> ElementKind {
    ElementKind::Graph {
        sources: vec![GraphLine {
            source: speed(),
            color: Rgb(255, 0, 0),
            width: 1.5,
        }],
        seconds: 10.0,
        min: 0.0,
        max: 100.0,
        grid,
    }
}

fn lights_kind(max_source: Option<Source>) -> ElementKind {
    ElementKind::ShiftLights {
        source: rpm(),
        max_source,
        count: 5,
        first_pct: 80.0,
        last_pct: 96.0,
        flash_pct: 98.0,
        colors: vec![Rgb(0, 255, 0), Rgb(255, 255, 0), Rgb(255, 0, 0)],
        off: Rgb(30, 30, 30),
    }
}

fn steering() -> Source {
    Source::Common(CommonChannel::Steering)
}
fn steering_lock() -> Source {
    Source::Common(CommonChannel::SteeringLock)
}

const MARKER: Rgb = Rgb(1, 2, 3);

fn wheel_kind(lock_source: Option<Source>, lock_deg: f32) -> ElementKind {
    ElementKind::SteeringWheel {
        source: steering(),
        lock_source,
        lock_deg,
        color: Rgb(200, 200, 200),
        marker: MARKER,
        rim_width: 4.0,
    }
}

/// A wheel in the 40 x 40 square at the top left: centre (20, 20), rim
/// radius 18.
fn wheel_widget(lock_source: Option<Source>, lock_deg: f32) -> Widget {
    widget(
        urect(0.0, 0.0, 40.0, 40.0),
        wheel_kind(lock_source, lock_deg),
    )
}

/// The outer end of the marker, the last op of a wheel.
fn marker_end(list: &DisplayList) -> (f32, f32) {
    match list.ops.last() {
        Some(DrawOp::Polyline { points, color, .. }) if *color == Rgba::from(MARKER) => points[1],
        other => panic!("no marker: {other:?}"),
    }
}

fn near(a: (f32, f32), b: (f32, f32)) {
    assert!(
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
        "{a:?} != {b:?}"
    );
}

fn texts(list: &DisplayList) -> Vec<(&str, Rgba)> {
    list.ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text { text, color, .. } => Some((text.as_str(), *color)),
            _ => None,
        })
        .collect()
}

fn background(unit: f32) -> DrawOp {
    DrawOp::Rect {
        r: rect(0.0, 0.0, 100.0 * unit, 40.0 * unit),
        color: Rgba(1, 2, 3, 200),
        radius: 4.0 * unit,
    }
}

#[test]
fn label() {
    let w = widget(
        urect(5.0, 5.0, 90.0, 30.0),
        ElementKind::Label {
            text: "SPEED".into(),
            px: 12.0,
            bold: false,
            color: Rgb(9, 9, 9),
            align: Align::Center,
        },
    );
    let list = build(&w, &TestValues::default(), 1.5, false, false);
    assert_eq!((list.width, list.height), (150, 60));
    assert_eq!(
        list.ops,
        vec![
            background(1.5),
            DrawOp::Text {
                // 5 * 1.5 = 7.5 rounds to 8; 95 * 1.5 = 142.5 rounds to 143.
                r: rect(8.0, 8.0, 135.0, 45.0),
                text: "SPEED".into(),
                px: 18.0,
                bold: false,
                color: Rgba(9, 9, 9, 255),
                align: Align::Center,
            },
        ]
    );
}

#[test]
fn value_with_format_and_thresholds() {
    let format = Format {
        decimals: 1,
        prefix: String::new(),
        suffix: " km/h".into(),
        style: FormatStyle::Number,
    };
    let th = vec![
        Threshold {
            at: 100.0,
            color: Rgb(255, 255, 0),
        },
        Threshold {
            at: 150.0,
            color: Rgb(255, 0, 0),
        },
    ];
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), value_kind(format, th));
    let at = |v: f32| {
        build(
            &w,
            &TestValues::default().with(&speed(), v),
            1.0,
            false,
            false,
        )
    };

    let list = at(123.44);
    assert_eq!(
        list.ops,
        vec![
            background(1.0),
            DrawOp::Text {
                r: rect(0.0, 0.0, 100.0, 40.0),
                text: "123.4 km/h".into(),
                px: 20.0,
                bold: true,
                color: Rgba(255, 255, 0, 255),
                align: Align::Right,
            },
        ]
    );
    // Below the first threshold: the element's colour.
    assert_eq!(
        texts(&at(99.0)),
        vec![("99.0 km/h", Rgba(255, 255, 255, 255))]
    );
    // Exactly at a threshold counts.
    assert_eq!(texts(&at(150.0))[0].1, Rgba(255, 0, 0, 255));
    // The shown value decides: 99.96 is shown as 100.0.
    assert_eq!(
        texts(&at(99.96)),
        vec![("100.0 km/h", Rgba(255, 255, 0, 255))]
    );
    // Missing values.
    let missing = build(&w, &TestValues::default(), 1.0, false, false);
    assert_eq!(
        texts(&missing),
        vec![("\u{2013}", Rgba(255, 255, 255, 255))]
    );
    assert_eq!(texts(&at(f32::NAN)), texts(&missing));
}

#[test]
fn change_below_display_precision_gives_an_equal_list() {
    let w = widget(
        urect(0.0, 0.0, 100.0, 40.0),
        value_kind(
            Format {
                decimals: 0,
                ..Format::default()
            },
            Vec::new(),
        ),
    );
    let vals = |v| TestValues::default().with(&speed(), v);
    assert_eq!(
        build(&w, &vals(120.1), 1.0, false, false),
        build(&w, &vals(120.3), 1.0, false, false)
    );
    assert_ne!(
        build(&w, &vals(120.1), 1.0, false, false),
        build(&w, &vals(120.6), 1.0, false, false)
    );

    // Bar: 100 px for 0..200, so 0.4 km/h is less than a pixel.
    let w = widget(
        urect(0.0, 0.0, 100.0, 10.0),
        bar_kind(Orientation::Horizontal, Vec::new()),
    );
    assert_eq!(
        build(&w, &vals(100.1), 1.0, false, false),
        build(&w, &vals(100.5), 1.0, false, false)
    );

    // Graph: points on half pixels (40 px for 0..100).
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), graph_kind(false));
    let hist = |v: f32| TestValues::default().with_history(&speed(), &[50.0, v]);
    assert_eq!(
        build(&w, &hist(50.0), 1.0, false, false),
        build(&w, &hist(50.2), 1.0, false, false)
    );

    // Shift lights: only the lit count matters.
    let w = widget(urect(0.0, 0.0, 100.0, 20.0), lights_kind(None));
    let r = |v| TestValues::default().with(&rpm(), v);
    assert_eq!(
        build(&w, &r(85.0), 1.0, false, false),
        build(&w, &r(87.9), 1.0, false, false)
    );
}

#[test]
fn bar_fills_and_clamps() {
    let th = vec![Threshold {
        at: 150.0,
        color: Rgb(255, 0, 0),
    }];
    let w = widget(
        urect(10.0, 5.0, 80.0, 30.0),
        bar_kind(Orientation::Horizontal, th.clone()),
    );
    let at = |v: f32| {
        build(
            &w,
            &TestValues::default().with(&speed(), v),
            1.0,
            false,
            false,
        )
    };
    let back = DrawOp::Rect {
        r: rect(10.0, 5.0, 80.0, 30.0),
        color: Rgba(40, 40, 40, 255),
        radius: 0.0,
    };
    let fill = |w: f32, c: Rgba| DrawOp::Rect {
        r: rect(10.0, 5.0, w, 30.0),
        color: c,
        radius: 0.0,
    };
    let green = Rgba(0, 200, 0, 255);
    assert_eq!(
        at(50.0).ops,
        vec![background(1.0), back.clone(), fill(20.0, green)]
    );
    // Above the range: full, in the threshold colour.
    assert_eq!(
        at(500.0).ops,
        vec![
            background(1.0),
            back.clone(),
            fill(80.0, Rgba(255, 0, 0, 255))
        ]
    );
    // Below the range or missing: only the background.
    assert_eq!(at(-10.0).ops, vec![background(1.0), back.clone()]);
    assert_eq!(at(f32::NAN).ops, vec![background(1.0), back.clone()]);
    let none = build(&w, &TestValues::default(), 1.0, false, false);
    assert_eq!(none.ops, vec![background(1.0), back]);

    // Vertical: from the bottom.
    let w = widget(
        urect(10.0, 5.0, 80.0, 30.0),
        bar_kind(Orientation::Vertical, th),
    );
    let list = build(
        &w,
        &TestValues::default().with(&speed(), 100.0),
        1.0,
        false,
        false,
    );
    assert_eq!(
        list.ops[2],
        DrawOp::Rect {
            r: rect(10.0, 20.0, 80.0, 15.0),
            color: green,
            radius: 0.0,
        }
    );
}

fn polylines(list: &DisplayList) -> Vec<&Vec<(f32, f32)>> {
    list.ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Polyline { points, .. } => Some(points),
            _ => None,
        })
        .collect()
}

#[test]
fn graph_lines_and_grid() {
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), graph_kind(true));
    let hist = |v: &[f32]| {
        build(
            &w,
            &TestValues::default().with_history(&speed(), v),
            1.0,
            false,
            false,
        )
    };
    // No samples or one sample: only background and grid.
    for samples in [&[][..], &[50.0][..]] {
        let list = hist(samples);
        assert_eq!(list.ops.len(), 4, "{samples:?}");
        assert!(polylines(&list).is_empty());
    }
    let list = hist(&[]);
    assert_eq!(
        list.ops[1..],
        [10.0, 20.0, 30.0].map(|y| DrawOp::Rect {
            r: rect(0.0, y, 100.0, 1.0),
            color: GRID,
            radius: 0.0,
        })
    );

    // Oldest left, newest right; clamped to min..max.
    let list = hist(&[0.0, 50.0, 100.0, 150.0, -20.0]);
    assert_eq!(
        list.ops[4],
        DrawOp::Polyline {
            points: vec![
                (0.0, 40.0),
                (25.0, 20.0),
                (50.0, 0.0),
                (75.0, 0.0),
                (100.0, 40.0)
            ],
            color: Rgba(255, 0, 0, 255),
            width: 1.5,
        }
    );

    // A missing sample breaks the line; a single point is dropped.
    let list = hist(&[10.0, 20.0, f32::NAN, 30.0, f32::INFINITY, 40.0, 50.0]);
    let lines = polylines(&list);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].len(), 2);
    assert_eq!(lines[1].len(), 2);

    // Without the grid.
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), graph_kind(false));
    let list = build(
        &w,
        &TestValues::default().with_history(&speed(), &[1.0, 2.0, 3.0]),
        1.0,
        false,
        false,
    );
    assert_eq!(list.ops.len(), 2);
}

/// Colours of the lights, left to right.
/// The polylines of a 10 px wide, 100 px high graph of `hist`.
fn narrow_graph(hist: &[f32]) -> DisplayList {
    let w = widget(urect(0.0, 0.0, 10.0, 100.0), graph_kind(false));
    build(
        &w,
        &TestValues::default().with_history(&speed(), hist),
        1.0,
        false,
        false,
    )
}

#[test]
fn long_history_keeps_the_minimum_and_maximum_of_each_column() {
    let hist: Vec<f32> = (0..1000u32).map(|i| (i * 37 % 101) as f32).collect();
    let list = narrow_graph(&hist);
    let lines = polylines(&list);
    assert_eq!(lines.len(), 1);
    let points = lines[0];
    // At most a pair per column, plus the first and last sample.
    assert!(points.len() <= 2 * 10 + 2, "{}", points.len());
    assert_eq!(points[0], (0.0, 100.0 - hist[0]));
    assert_eq!(*points.last().unwrap(), (10.0, 100.0 - hist[999]));
    assert!(points.windows(2).all(|p| p[0].0 <= p[1].0));
    let step = 10.0 / 999.0;
    for col in 0..10usize {
        let idx: Vec<usize> = (0..1000)
            .filter(|&i| (step * i as f32) as usize == col)
            .collect();
        let (lo, hi) = idx.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &i| {
            (lo.min(hist[i]), hi.max(hist[i]))
        });
        for want in [lo, hi] {
            let found = idx.iter().any(|&i| {
                hist[i] == want && points.contains(&(half(step * i as f32), 100.0 - want))
            });
            assert!(found, "column {col}, value {want}");
        }
    }
}

#[test]
fn long_history_keeps_gaps_and_the_ends_of_each_part() {
    let mut hist: Vec<f32> = (0..600u32).map(|i| (i * 7 % 100) as f32).collect();
    for s in &mut hist[200..300] {
        *s = f32::NAN;
    }
    let list = narrow_graph(&hist);
    let lines = polylines(&list);
    assert_eq!(lines.len(), 2);
    let step = 10.0 / 599.0;
    let at = |i: usize| (half(step * i as f32), 100.0 - hist[i]);
    assert_eq!(lines[0][0], at(0));
    assert_eq!(*lines[0].last().unwrap(), at(199));
    assert_eq!(lines[1][0], at(300));
    assert_eq!(*lines[1].last().unwrap(), at(599));
}

#[test]
fn history_of_two_samples_per_column_is_drawn_unchanged() {
    // 20 samples over 10 px: every sample stays.
    let hist: Vec<f32> = (0..20u32).map(|i| (i * 13 % 100) as f32).collect();
    let list = narrow_graph(&hist);
    let step = 10.0 / 19.0;
    let want: Vec<(f32, f32)> = hist
        .iter()
        .enumerate()
        .map(|(i, v)| (half(step * i as f32), 100.0 - v))
        .collect();
    assert_eq!(polylines(&list), [&want]);
}

#[test]
fn build_into_reuses_graph_point_buffers() {
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), graph_kind(false));
    let v = TestValues::default().with_history(&speed(), &[1.0, 50.0, 2.0, 60.0]);
    let mut out = build(&w, &v, 1.0, false, false);
    let ptr = polylines(&out)[0].as_ptr();
    build_into(&w, &v, 1.0, false, false, &mut out);
    assert_eq!(polylines(&out)[0].as_ptr(), ptr);
    assert_eq!(out, build(&w, &v, 1.0, false, false));
}

fn lights(list: &DisplayList) -> Vec<Rgba> {
    list.ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Circle { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

#[test]
fn shift_lights_light_up_at_their_steps() {
    // Steps at 80, 84, 88, 92, 96 %.
    let w = widget(urect(0.0, 0.0, 100.0, 20.0), lights_kind(Some(max_rpm())));
    let at = |pct: f32, phase: bool| {
        let v = TestValues::default()
            .with(&rpm(), pct * 80.0)
            .with(&max_rpm(), 8000.0);
        lights(&build(&w, &v, 1.0, false, phase))
    };
    let (g, y, r, off) = (
        Rgba(0, 255, 0, 255),
        Rgba(255, 255, 0, 255),
        Rgba(255, 0, 0, 255),
        Rgba(30, 30, 30, 255),
    );
    assert_eq!(at(79.9, true), vec![off; 5]);
    assert_eq!(at(80.0, true), vec![g, off, off, off, off]);
    assert_eq!(at(87.99, true), vec![g, g, off, off, off]);
    assert_eq!(at(88.0, true), vec![g, g, y, off, off]);
    assert_eq!(at(96.0, true), vec![g, g, y, y, r]);
    // Flash: all in the last colour, or all off.
    assert_eq!(at(98.0, true), vec![r; 5]);
    assert_eq!(at(98.0, false), vec![off; 5]);
    // Missing maximum: all off.
    let v = TestValues::default().with(&rpm(), 7000.0);
    assert_eq!(lights(&build(&w, &v, 1.0, false, true)), vec![off; 5]);

    // Layout: cells of 20 px, diameter min(20, 20) * 0.8.
    let list = build(&w, &TestValues::default(), 1.0, false, false);
    assert_eq!(
        list.ops[1],
        DrawOp::Circle {
            c: (10.0, 10.0),
            radius: 8.0,
            color: off,
        }
    );

    // Without a maximum the source is the percentage.
    let w = widget(urect(0.0, 0.0, 100.0, 20.0), lights_kind(None));
    let v = TestValues::default().with(&rpm(), 84.0);
    assert_eq!(
        lights(&build(&w, &v, 1.0, false, false)),
        vec![g, g, off, off, off]
    );
}

#[test]
fn edit_mode_adds_an_outline() {
    let w = Widget {
        size: Size { w: 100.0, h: 40.0 },
        ..Widget::default()
    };
    let plain = build(&w, &TestValues::default(), 1.0, false, false);
    let edit = build(&w, &TestValues::default(), 1.0, true, false);
    assert_eq!(plain.ops.len(), 1);
    assert_eq!(edit.ops[..1], plain.ops[..]);
    let c = Rgba::from(EDIT_OUTLINE);
    let r = |x, y, w, h| DrawOp::Rect {
        r: rect(x, y, w, h),
        color: c,
        radius: 0.0,
    };
    assert_eq!(
        edit.ops[1..],
        [
            r(0.0, 0.0, 100.0, 2.0),
            r(0.0, 38.0, 100.0, 2.0),
            r(0.0, 0.0, 2.0, 40.0),
            r(98.0, 0.0, 2.0, 40.0),
        ]
    );
}

#[test]
fn bad_input_does_not_panic() {
    let kinds = [
        ElementKind::Label {
            text: String::new(),
            px: f32::NAN,
            bold: false,
            color: Rgb::WHITE,
            align: Align::Left,
        },
        value_kind(Format::default(), Vec::new()),
        bar_kind(Orientation::Vertical, Vec::new()),
        graph_kind(true),
        lights_kind(Some(max_rpm())),
        wheel_kind(Some(steering_lock()), f32::NAN),
        ElementKind::SteeringWheel {
            source: steering(),
            lock_source: None,
            lock_deg: f32::INFINITY,
            color: Rgb::WHITE,
            marker: Rgb::BLACK,
            rim_width: f32::NAN,
        },
        ElementKind::ShiftLights {
            source: rpm(),
            max_source: None,
            count: 0,
            first_pct: f32::NAN,
            last_pct: f32::NAN,
            flash_pct: f32::NAN,
            colors: Vec::new(),
            off: Rgb::BLACK,
        },
        ElementKind::ShiftLights {
            source: rpm(),
            max_source: None,
            count: 1,
            first_pct: 50.0,
            last_pct: 50.0,
            flash_pct: 99.0,
            colors: Vec::new(),
            off: Rgb::BLACK,
        },
    ];
    let nan_values = TestValues::default()
        .with(&speed(), f32::NAN)
        .with(&rpm(), f32::INFINITY)
        .with(&max_rpm(), 0.0)
        .with_history(&speed(), &[f32::NAN, f32::NAN, f32::NEG_INFINITY]);
    let rects = [
        urect(0.0, 0.0, 100.0, 40.0),
        urect(f32::NAN, 0.0, 10.0, 10.0),
        urect(0.0, 0.0, 0.0, 0.0),
        urect(0.0, 0.0, -5.0, 10.0),
        urect(1e30, 1e30, f32::INFINITY, 1.0),
    ];
    for kind in &kinds {
        for at in rects {
            let mut w = widget(at, kind.clone());
            for unit in [1.0, 0.0, -1.0, f32::NAN, 1e-6] {
                let _ = build(&w, &nan_values, unit, true, true);
                let _ = build(&w, &TestValues::default(), unit, false, false);
            }
            w.size = Size { w: 0.0, h: 0.0 };
            let list = build(&w, &nan_values, 1.0, true, true);
            assert!(list.ops.is_empty() && list.width == 0);
        }
    }
    // Ranges without a span, NaN limits.
    for (min, max) in [(5.0, 5.0), (f32::NAN, 1.0), (0.0, f32::INFINITY)] {
        let w = widget(
            urect(0.0, 0.0, 100.0, 40.0),
            ElementKind::Bar {
                source: speed(),
                min,
                max,
                orientation: Orientation::Horizontal,
                color: Rgb::WHITE,
                background: Rgb::BLACK,
                thresholds: Vec::new(),
            },
        );
        let list = build(
            &w,
            &TestValues::default().with(&speed(), 5.0),
            1.0,
            false,
            false,
        );
        assert_eq!(list.ops.len(), 2);
    }
    // An empty widget is its background.
    let empty = Widget::default();
    let list = build(&empty, &TestValues::default(), 1.0, false, false);
    assert_eq!(list.ops.len(), 1);
    // NaN results compare equal, so NaN input does not force redraws.
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), graph_kind(true));
    assert_eq!(
        build(&w, &nan_values, 1.0, false, false),
        build(&w, &nan_values, 1.0, false, false)
    );
}

#[test]
fn build_into_replaces_the_list_and_keeps_its_allocation() {
    let w = widget(urect(0.0, 0.0, 100.0, 40.0), lights_kind(Some(max_rpm())));
    let v = TestValues::default()
        .with(&rpm(), 7000.0)
        .with(&max_rpm(), 8000.0);
    let mut out = build(&w, &v, 2.0, true, false);
    let capacity = out.ops.capacity();
    let ptr = out.ops.as_ptr();
    build_into(&w, &v, 1.0, false, false, &mut out);
    assert_eq!(out, build(&w, &v, 1.0, false, false));
    assert_eq!((out.ops.capacity(), out.ops.as_ptr()), (capacity, ptr));
    // An invalid unit empties the list.
    build_into(&w, &v, f32::NAN, false, false, &mut out);
    assert_eq!(out, DisplayList::default());
}

#[test]
fn steering_wheel_shape() {
    let w = wheel_widget(Some(steering_lock()), 540.0);
    let list = build(
        &w,
        &TestValues::default().with(&steering(), 0.0),
        1.0,
        false,
        false,
    );
    // Background, rim, three spokes, hub, marker.
    assert_eq!(list.ops.len(), 7);
    let DrawOp::Polyline { points, width, .. } = &list.ops[1] else {
        panic!("rim");
    };
    assert_eq!(points.len(), 49);
    assert_eq!(points.first(), points.last());
    assert_eq!(*width, 4.0);
    for p in points {
        let d = ((p.0 - 20.0).powi(2) + (p.1 - 20.0).powi(2)).sqrt();
        assert!((d - 18.0).abs() < 0.01, "{p:?}");
    }
    for op in &list.ops[2..5] {
        let DrawOp::Polyline { points, width, .. } = op else {
            panic!("spoke");
        };
        assert_eq!(points[0], (20.0, 20.0));
        assert_eq!(*width, 3.0);
    }
    let DrawOp::Circle { c, radius, .. } = &list.ops[5] else {
        panic!("hub");
    };
    assert_eq!(*c, (20.0, 20.0));
    assert!((radius - 18.0 * 0.18).abs() < 1e-4);
    // Straight ahead: the marker is at the top, spokes left, bottom, right.
    near(marker_end(&list), (20.0, 2.0));
    let ends: Vec<_> = list.ops[2..5]
        .iter()
        .map(|op| match op {
            DrawOp::Polyline { points, .. } => points[1],
            _ => unreachable!(),
        })
        .collect();
    near(ends[0], (38.0, 20.0));
    near(ends[1], (20.0, 38.0));
    near(ends[2], (2.0, 20.0));
}

#[test]
fn steering_wheel_marker_follows_steering_and_lock() {
    // (steer, lock from the source, expected marker end). Positive steering
    // turns the wheel clockwise by steer * lock / 2; the top goes to the
    // right (+90) for a quarter turn.
    let (s45, c45) = (45f32.to_radians().sin(), 45f32.to_radians().cos());
    let k = 18.0;
    let cases = [
        (0.0, 540.0, (20.0, 2.0)),
        // +270 degrees clockwise: the left side.
        (1.0, 540.0, (2.0, 20.0)),
        // -135 degrees (anticlockwise): down and to the left.
        (-0.5, 540.0, (20.0 - k * s45, 20.0 + k * c45)),
        (0.0, 900.0, (20.0, 2.0)),
        // +450 = +90 degrees: the right side.
        (1.0, 900.0, (38.0, 20.0)),
        // -225 = +135 degrees: down and to the right.
        (-0.5, 900.0, (20.0 + k * s45, 20.0 + k * c45)),
    ];
    for (steer, lock, want) in cases {
        let w = wheel_widget(Some(steering_lock()), 540.0);
        let v = TestValues::default()
            .with(&steering(), steer)
            .with(&steering_lock(), lock);
        let list = build(&w, &v, 1.0, false, false);
        near(marker_end(&list), want);
    }
}

#[test]
fn steering_wheel_lock_falls_back_to_the_default() {
    let steer = TestValues::default().with(&steering(), 1.0);
    let w = wheel_widget(Some(steering_lock()), 900.0);
    // No value, zero, negative and NaN all use `lock_deg` (900 -> 450 -> 90).
    for lock in [None, Some(0.0), Some(-5.0), Some(f32::NAN)] {
        let v = match lock {
            Some(l) => TestValues::default()
                .with(&steering(), 1.0)
                .with(&steering_lock(), l),
            None => TestValues::default().with(&steering(), 1.0),
        };
        near(marker_end(&build(&w, &v, 1.0, false, false)), (38.0, 20.0));
    }
    // No lock source at all, even though a value exists.
    let w = wheel_widget(None, 900.0);
    let v = steer.with(&steering_lock(), 540.0);
    near(marker_end(&build(&w, &v, 1.0, false, false)), (38.0, 20.0));
    // The lock is kept within 90..1440: 90 -> 45 degrees.
    let w = wheel_widget(None, 10.0);
    let v = TestValues::default().with(&steering(), 1.0);
    let s = 45f32.to_radians().sin() * 18.0;
    near(
        marker_end(&build(&w, &v, 1.0, false, false)),
        (20.0 + s, 20.0 - s),
    );
}

#[test]
fn steering_wheel_missing_or_extreme_steering() {
    let w = wheel_widget(None, 540.0);
    let none = build(&w, &TestValues::default(), 1.0, false, false);
    near(marker_end(&none), (20.0, 2.0));
    // Steering beyond -1..1 is clamped.
    let v = TestValues::default().with(&steering(), 7.0);
    let full = TestValues::default().with(&steering(), 1.0);
    assert_eq!(
        build(&w, &v, 1.0, false, false),
        build(&w, &full, 1.0, false, false)
    );
}

#[test]
fn steering_wheel_ignores_changes_below_half_a_degree() {
    let w = wheel_widget(None, 540.0);
    // 270 degrees at full steering: 0.5 degrees is 1/540 of the steering.
    let at = |steer: f32| {
        build(
            &w,
            &TestValues::default().with(&steering(), steer),
            1.0,
            false,
            false,
        )
    };
    assert_eq!(at(0.5), at(0.5 + 0.0004));
    assert_eq!(at(0.5), at(0.5 - 0.0004));
    assert_ne!(at(0.5), at(0.5 + 0.004));
}

#[test]
fn steering_wheel_too_small_draws_nothing() {
    // Radius 3 - 2 = 1 or less.
    let w = widget(urect(0.0, 0.0, 6.0, 6.0), wheel_kind(None, 540.0));
    let list = build(&w, &TestValues::default(), 1.0, false, false);
    assert_eq!(list.ops, vec![background(1.0)]);
    // The same wheel at twice the scale has a radius of 6 - 4 = 2.
    let list = build(&w, &TestValues::default(), 2.0, false, false);
    assert_eq!(list.ops.len(), 7);
}
