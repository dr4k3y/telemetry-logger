use super::*;
use crate::expr::MAX_DEPTH;
use crate::widget::{Computed, Element, ElementKind};

fn computed(list: &[(&str, &str)]) -> Vec<Computed> {
    list.iter()
        .map(|(n, f)| Computed {
            name: n.to_string(),
            formula: f.to_string(),
        })
        .collect()
}

fn value_of(source: Source) -> Element {
    Element {
        rect: Default::default(),
        kind: ElementKind::Value {
            source,
            format: Default::default(),
            px: 16.0,
            bold: false,
            align: Default::default(),
            color: crate::Rgb::WHITE,
            thresholds: Vec::new(),
        },
    }
}

fn widget(list: &[(&str, &str)]) -> Widget {
    Widget {
        computed: computed(list),
        ..Widget::default()
    }
}

fn names(c: &CompiledWidget) -> Vec<&str> {
    c.order().iter().map(|(n, _)| n.as_str()).collect()
}

fn failed(errors: &[CompileError]) -> Vec<&str> {
    errors.iter().map(|e| e.channel.as_str()).collect()
}

#[test]
fn valid_channels_compile() {
    let w = widget(&[
        ("balance", "throttle - brake"),
        ("pct", "rpm / max_rpm * 100"),
    ]);
    let (c, errors) = w.compile();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(names(&c), ["balance", "pct"]);
    let get = |s: &Source| match s {
        Source::Common(CommonChannel::Throttle) => Some(0.75),
        Source::Common(CommonChannel::Brake) => Some(0.25),
        _ => None,
    };
    assert_eq!(c.order()[0].1.eval(&get), Some(0.5));
    assert_eq!(c.order()[1].1.eval(&get), None);
}

#[test]
fn empty_widget() {
    let (c, errors) = Widget::default().compile();
    assert!(c.order().is_empty());
    assert!(errors.is_empty());
    assert!(c.leaf_sources(&Widget::default()).is_empty());
}

#[test]
fn chain_is_ordered_dependencies_first() {
    // Listed in the worst order: c uses b, b uses a.
    let w = widget(&[("c", "b * 2"), ("b", "a + 1"), ("a", "rpm")]);
    let (compiled, errors) = w.compile();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(names(&compiled), ["a", "b", "c"]);

    // Evaluating in order gives the right answer.
    let mut values: Vec<(String, f32)> = Vec::new();
    for (name, e) in compiled.order() {
        let get = |s: &Source| match s {
            Source::Common(CommonChannel::Rpm) => Some(10.0),
            Source::Computed(n) => values.iter().find(|(k, _)| k == n).map(|(_, v)| *v),
            _ => None,
        };
        let v = e.eval(&get).unwrap();
        values.push((name.clone(), v));
    }
    assert_eq!(values.last().unwrap().1, 22.0);
}

#[test]
fn original_order_is_kept_when_possible() {
    let w = widget(&[("x", "rpm"), ("y", "speed"), ("z", "x + y")]);
    let (c, errors) = w.compile();
    assert!(errors.is_empty());
    assert_eq!(names(&c), ["x", "y", "z"]);
}

#[test]
fn syntax_error_has_a_column() {
    let w = widget(&[("good", "rpm"), ("bad", "rpm + * 2")]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["good"]);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].channel, "bad");
    assert_eq!(errors[0].column, Some(6));
    assert_eq!(
        errors[0].to_string(),
        "bad: at character 7: expected a value, found '*'"
    );
}

#[test]
fn dependents_of_invalid_channels_are_dropped() {
    let w = widget(&[
        ("a", "rpm +"),
        ("b", "a * 2"),
        ("c", "b + 1"),
        ("d", "speed"),
    ]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["d"]);
    assert_eq!(failed(&errors), ["a", "b", "c"]);
    assert!(errors[1].message.contains("'a'"));
    assert!(errors[2].message.contains("'b'"));
}

#[test]
fn unknown_computed_channel_is_reported() {
    let (c, errors) = widget(&[("a", "ghost + 1")]).compile();
    assert!(c.order().is_empty());
    assert_eq!(errors[0].message, "unknown name 'ghost'");
    assert_eq!(errors[0].column, Some(0));
}

#[test]
fn cycles_are_rejected_and_every_member_reported() {
    let w = widget(&[
        ("a", "b + 1"),
        ("b", "a"),
        ("c", "a * 2"),
        ("self_ref", "self_ref + 1"),
        ("ok", "rpm"),
        ("x", "y"),
        ("y", "z"),
        ("z", "x"),
    ]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["ok"]);
    assert_eq!(failed(&errors), ["a", "b", "c", "self_ref", "x", "y", "z"]);
    let in_cycle = |name: &str| {
        errors
            .iter()
            .find(|e| e.channel == name)
            .unwrap()
            .message
            .contains("part of a circular")
            && errors
                .iter()
                .find(|e| e.channel == name)
                .unwrap()
                .message
                .starts_with("it is part")
    };
    for name in ["a", "b", "self_ref", "x", "y", "z"] {
        assert!(in_cycle(name), "{name}");
    }
    // c is only behind the cycle.
    assert!(!in_cycle("c"));
}

#[test]
fn name_clashes_are_rejected() {
    let w = widget(&[
        ("rpm", "speed"),
        ("delta", "speed"),
        ("abs", "speed"),
        ("max", "speed"),
        ("fine", "speed"),
    ]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["fine"]);
    assert_eq!(failed(&errors), ["rpm", "delta", "abs", "max"]);
    assert!(errors[0].message.contains("common channel"));
    assert!(errors[1].message.contains("timing value"));
    assert!(errors[2].message.contains("function"));
}

#[test]
fn bad_and_duplicate_names_are_rejected() {
    let w = widget(&[
        ("", "1"),
        ("two words", "1"),
        ("1st", "1"),
        ("dup", "1"),
        ("dup", "2"),
        ("fine", "3"),
    ]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["fine"]);
    assert_eq!(failed(&errors), ["", "two words", "1st", "dup", "dup"]);
    assert!(errors[3].message.contains("more than one"));
}

#[test]
fn depth_limit_is_reported() {
    let deep = format!(
        "{}1{}",
        "(".repeat(MAX_DEPTH + 1),
        ")".repeat(MAX_DEPTH + 1)
    );
    let ok = format!("{}1{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
    let w = widget(&[("deep", &deep), ("ok", &ok)]);
    let (c, errors) = w.compile();
    assert_eq!(names(&c), ["ok"]);
    assert_eq!(failed(&errors), ["deep"]);
    assert!(errors[0].message.contains("too deeply"));
}

#[test]
fn leaf_sources_expand_computed_channels() {
    let load = Source::Channel {
        game: "acr".into(),
        name: "wheel_load FL".into(),
    };
    let mut w = widget(&[
        ("a", "rpm / max_rpm"),
        ("b", "a * {acr:wheel_load FL} + rpm"),
        ("c", "b - delta"),
        ("broken", "rpm +"),
        ("unused", "fuel"),
    ]);
    w.elements = vec![
        value_of(Source::Computed("c".into())),
        value_of(Source::Common(CommonChannel::Speed)),
        value_of(Source::Computed("a".into())),
        value_of(Source::Computed("broken".into())),
        value_of(Source::Computed("missing".into())),
        value_of(Source::Common(CommonChannel::Rpm)),
    ];
    let (compiled, errors) = w.compile();
    assert_eq!(failed(&errors), ["broken"]);
    let leaves = compiled.leaf_sources(&w);
    assert_eq!(
        leaves,
        vec![
            Source::Common(CommonChannel::Rpm),
            Source::Common(CommonChannel::MaxRpm),
            load,
            Source::Timing(TimingValue::Delta),
            Source::Common(CommonChannel::Speed),
        ]
    );
    assert!(!leaves.iter().any(|s| matches!(s, Source::Computed(_))));
}
