use tl_analysis::ValueKind;

use super::*;
use crate::widget::{Computed, Element, GraphLine};
use crate::{Rgb, TimingValue, URect};

fn com(c: CommonChannel) -> Source {
    Source::Common(c)
}

fn graph(sources: &[Source], seconds: f32) -> Element {
    Element {
        rect: URect::default(),
        kind: ElementKind::Graph {
            sources: sources
                .iter()
                .map(|s| GraphLine {
                    source: s.clone(),
                    color: Rgb::WHITE,
                    width: 1.0,
                })
                .collect(),
            seconds,
            min: 0.0,
            max: 100.0,
            grid: false,
        },
    }
}

fn widget(computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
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

fn common(c: CommonChannel) -> Option<&'static str> {
    match c {
        CommonChannel::Speed => Some("speed_kmh"),
        CommonChannel::Fuel => Some("fuel"),
        _ => None,
    }
}

fn channel(name: &str) -> Channel {
    Channel {
        page: "physics",
        group: "g",
        name: name.to_string(),
        offset: 0,
        kind: ValueKind::F32,
        unit: "",
        scale: 1.0,
        add: 0.0,
    }
}

#[test]
fn history_lengths_are_clamped() {
    assert_eq!(history_len(5.0, 20.0), 100);
    assert_eq!(history_len(2.01, 10.0), 21);
    assert_eq!(history_len(0.0, 20.0), MIN_HISTORY);
    assert_eq!(history_len(0.01, 1.0), MIN_HISTORY);
    assert_eq!(history_len(-3.0, 20.0), MIN_HISTORY);
    assert_eq!(history_len(f32::NAN, 20.0), MIN_HISTORY);
    assert_eq!(history_len(1.0, f32::NAN), MIN_HISTORY);
    assert_eq!(history_len(10_000.0, 20.0), MAX_HISTORY);
    assert_eq!(history_len(f32::INFINITY, 20.0), MAX_HISTORY);
    assert_eq!(history_len(90.0, 20.0), MAX_HISTORY);
}

#[test]
fn history_times_step_back_from_the_last_value() {
    assert_eq!(history_time(10.0, 99, 100, 20.0), 10.0);
    assert_eq!(history_time(10.0, 98, 100, 20.0), 9.95);
    assert_eq!(history_time(10.0, 0, 100, 20.0), 10.0 - 99.0 / 20.0);
    // An index past the end is at `t` too.
    assert_eq!(history_time(10.0, 200, 100, 20.0), 10.0);
}

#[test]
fn whole_steps_are_counted() {
    assert_eq!(whole_steps(1.0, 1.05, 20.0), Some(1));
    assert_eq!(whole_steps(12.03, 12.03 + 7.0 / 20.0, 20.0), Some(7));
    assert_eq!(
        whole_steps(1e4 + 0.01, 1e4 + 0.01 + 3.0 / 20.0, 20.0),
        Some(3)
    );
    // No move, a move back, part of a step, too far, no number.
    assert_eq!(whole_steps(1.0, 1.0, 20.0), None);
    assert_eq!(whole_steps(1.0, 0.95, 20.0), None);
    assert_eq!(whole_steps(1.0, 1.06, 20.0), None);
    assert_eq!(whole_steps(0.0, 1e6, 20.0), None);
    assert_eq!(whole_steps(0.0, f64::NAN, 20.0), None);
    assert_eq!(whole_steps(f64::NAN, 1.0, 20.0), None);
}

fn two_histories() -> Vec<History> {
    vec![
        History {
            source: com(CommonChannel::Speed),
            values: vec![f32::NAN; 4],
        },
        History {
            source: com(CommonChannel::Fuel),
            values: vec![f32::NAN; 2],
        },
    ]
}

/// The value of history `h` `back` samples before a newest one at `t`.
fn value_at(t: usize, back: usize, h: usize) -> Option<f32> {
    (h != 1 || back != 1).then_some((t * 100 + h * 10) as f32 - back as f32)
}

#[test]
fn histories_are_made_again_or_shifted() {
    let make = |t: usize, steps: Option<usize>, hs: &mut [History]| {
        update_histories(hs, steps, &mut |back, h| value_at(t, back, h));
    };
    let mut full = two_histories();
    make(5, None, &mut full);
    assert_eq!(
        full[0].values,
        [500.0 - 3.0, 500.0 - 2.0, 500.0 - 1.0, 500.0]
    );
    // The value of history 1 at `back` 1 is missing.
    assert!(full[1].values[0].is_nan());
    assert_eq!(full[1].values[1], 510.0);

    // Newer values come from `point` only; the rest moves.
    let mut hs = full.clone();
    let mut calls = Vec::new();
    update_histories(&mut hs, Some(2), &mut |back, h| {
        calls.push((back, h));
        value_at(7, back, h)
    });
    assert_eq!(calls, [(0, 0), (0, 1), (1, 0), (1, 1)]);
    assert_eq!(hs[0].values[..2], full[0].values[2..]);
    assert_eq!(hs[0].values[2..], [700.0 - 1.0, 700.0]);
    assert!(hs[1].values[0].is_nan());
    assert_eq!(hs[1].values[1], 710.0);

    // A move of one step: the old values move, the newest is made again.
    let mut a = full.clone();
    make(6, Some(1), &mut a);
    assert_eq!(a[0].values, [500.0 - 2.0, 500.0 - 1.0, 500.0, 600.0]);
    assert_eq!(a[1].values, [510.0, 610.0]);

    // A move past the length makes everything again.
    let mut c = full.clone();
    make(9, Some(9), &mut c);
    let mut d = two_histories();
    make(9, None, &mut d);
    let bits = |hs: &[History]| -> Vec<Vec<u32>> {
        hs.iter()
            .map(|h| h.values.iter().map(|v| v.to_bits()).collect())
            .collect()
    };
    assert_eq!(bits(&c), bits(&d));

    // No histories, nothing to do.
    update_histories(&mut [], None, &mut |_, _| panic!("no point"));
}

#[test]
fn graph_histories_take_the_longest_graph_of_each_source() {
    let speed = com(CommonChannel::Speed);
    let balance = Source::Computed("balance".into());
    let w = widget(
        &[],
        vec![
            graph(&[speed.clone(), balance.clone()], 1.0),
            graph(std::slice::from_ref(&balance), 2.0),
            graph(std::slice::from_ref(&speed), 0.5),
        ],
    );
    let h = graph_histories(&w, 10.0);
    assert_eq!(h.len(), 2);
    assert_eq!(h[0].source, speed);
    assert_eq!(h[0].values.len(), 10);
    assert_eq!(h[1].source, balance);
    assert_eq!(h[1].values.len(), 20);
    assert!(h.iter().all(|h| h.values.iter().all(|v| v.is_nan())));
    assert_eq!(history_of(&h, &balance).len(), 20);
    assert!(history_of(&h, &com(CommonChannel::Rpm)).is_empty());
    // No graphs, no histories.
    assert!(graph_histories(&Widget::default(), 10.0).is_empty());
}

#[test]
fn computed_channels_are_evaluated_in_order() {
    let w = widget(
        &[
            ("twice", "balance * 2"),
            ("balance", "throttle - brake"),
            ("broken", "nope + 1"),
            ("missing", "fuel + 1"),
        ],
        Vec::new(),
    );
    let (compiled, _errors) = w.compile();
    let order = compiled.order();
    let leaf = |s: &Source| match s {
        Source::Common(CommonChannel::Throttle) => Some(80.0),
        Source::Common(CommonChannel::Brake) => Some(30.0),
        _ => None,
    };
    let mut out = vec![None; order.len()];
    eval_in_order(order, &leaf, &mut out);
    assert_eq!(computed_value(order, &out, "balance"), Some(50.0));
    assert_eq!(computed_value(order, &out, "twice"), Some(100.0));
    assert_eq!(computed_value(order, &out, "broken"), None);
    assert_eq!(computed_value(order, &out, "missing"), None);
    assert_eq!(computed_value(order, &out, "unknown"), None);

    // A short output takes only the first channels.
    let mut short = vec![Some(-1.0); 1];
    eval_in_order(order, &leaf, &mut short);
    assert_eq!(short, [Some(50.0)]);
    assert_eq!(computed_value(order, &short, "twice"), None);
}

#[test]
fn sources_name_their_channels() {
    let fl = Source::Channel {
        game: "acr".into(),
        name: "wheel_load FL".into(),
    };
    assert_eq!(
        com(CommonChannel::Speed).channel_name("acr", &common),
        Some("speed_kmh")
    );
    assert_eq!(com(CommonChannel::Rpm).channel_name("acr", &common), None);
    assert_eq!(fl.channel_name("acr", &common), Some("wheel_load FL"));
    assert_eq!(fl.channel_name("lmu", &common), None);
    assert_eq!(
        Source::Computed("x".into()).channel_name("acr", &common),
        None
    );
    assert_eq!(
        Source::Timing(TimingValue::Delta).channel_name("acr", &common),
        None
    );

    let channels = [channel("speed_kmh"), channel("wheel_load FL")];
    let found = |s: &Source| {
        s.find_channel("acr", &common, &channels)
            .map(|c| c.name.as_str())
    };
    assert_eq!(found(&com(CommonChannel::Speed)), Some("speed_kmh"));
    assert_eq!(found(&fl), Some("wheel_load FL"));
    // Mapped, but not in the list.
    assert_eq!(found(&com(CommonChannel::Fuel)), None);
    assert_eq!(found(&com(CommonChannel::Rpm)), None);
}
