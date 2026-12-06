//! The evaluation core shared by every [`Values`](crate::Values) provider:
//! sample values, recorded values in the viewer and live values in the
//! overlay.
//!
//! It holds what they must agree on: how long a graph history is, which
//! sources keep one, how computed channels are evaluated in order, and which
//! game channel serves a leaf source. Where the leaf values come from stays
//! with each provider.

use tl_analysis::{Channel, CommonChannel};

use crate::expr::Expr;
use crate::source::Source;
use crate::widget::{ElementKind, Widget};

/// Most values one graph history keeps.
pub const MAX_HISTORY: usize = 1800;
/// Fewest values one graph history keeps.
pub const MIN_HISTORY: usize = 2;

/// Number of values a graph of `seconds` keeps at `hz` samples a second:
/// `ceil(seconds * hz)`, at least [`MIN_HISTORY`] and at most
/// [`MAX_HISTORY`]. NaN and negative products give [`MIN_HISTORY`].
pub fn history_len(seconds: f32, hz: f32) -> usize {
    let n = (seconds * hz).ceil();
    // `as` saturates (NaN gives 0), so every product lands in the range.
    (n as usize).clamp(MIN_HISTORY, MAX_HISTORY)
}

/// Time of the value `back` samples before the newest one, when the newest
/// is at `t` and the history is sampled at `hz`.
pub fn time_back(t: f64, back: usize, hz: f64) -> f64 {
    t - back as f64 / hz
}

/// Time of value `i` of a history of `n` values whose last value is at `t`,
/// sampled at `hz`.
pub fn history_time(t: f64, i: usize, n: usize, hz: f64) -> f64 {
    time_back(t, n.saturating_sub(i + 1), hz)
}

/// Past values of one graph source, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    pub source: Source,
    pub values: Vec<f32>,
}

/// One history for every source the graphs of `widget` draw, in order of
/// first use. Each is as long as the longest graph of that source needs at
/// `hz` (see [`history_len`]) and filled with NaN.
pub fn graph_histories(widget: &Widget, hz: f32) -> Vec<History> {
    let mut out: Vec<History> = Vec::new();
    for e in &widget.elements {
        let ElementKind::Graph {
            sources, seconds, ..
        } = &e.kind
        else {
            continue;
        };
        let len = history_len(*seconds, hz);
        for line in sources {
            match out.iter_mut().find(|h| h.source == line.source) {
                Some(h) if h.values.len() < len => h.values.resize(len, f32::NAN),
                Some(_) => {}
                None => out.push(History {
                    source: line.source.clone(),
                    values: vec![f32::NAN; len],
                }),
            }
        }
    }
    out
}

/// The values of the history of `s`; empty when no graph draws it.
pub fn history_of<'a>(histories: &'a [History], s: &Source) -> &'a [f32] {
    histories
        .iter()
        .find(|h| &h.source == s)
        .map_or(&[], |h| h.values.as_slice())
}

/// The number of whole sample steps (at least one, at most [`MAX_HISTORY`])
/// that `new` is ahead of `old` at `hz`, or `None` for any other move: back,
/// not a whole number of steps, or further than a history reaches. The
/// histories of a move by `Some(k)` can be shifted by `k` (see
/// [`update_histories`]).
pub fn whole_steps(old: f64, new: f64, hz: f64) -> Option<usize> {
    let d = (new - old) * hz;
    let k = d.round();
    // NaN fails every comparison.
    (k >= 1.0 && k <= MAX_HISTORY as f64 && (d - k).abs() < 1e-9).then_some(k as usize)
}

/// Brings `histories` to a new time. With `steps` of `Some(k)` (see
/// [`whole_steps`]) the values stay and move `k` places towards the start,
/// and only the newest `k` of each are made again; with `None` every value
/// is made again. Does not allocate.
///
/// `point(back, h)` gives the value of history `h` (an index into
/// `histories`) `back` samples before the newest one, as [`time_back`]
/// counts. It is called for `back` from 0 up, and for every history with a
/// value there, so a caller can keep what it computed for the last `back`.
/// `None` becomes NaN.
pub fn update_histories(
    histories: &mut [History],
    steps: Option<usize>,
    point: &mut dyn FnMut(usize, usize) -> Option<f32>,
) {
    let fresh = match steps {
        Some(k) => {
            for h in histories.iter_mut() {
                if k < h.values.len() {
                    h.values.copy_within(k.., 0);
                }
            }
            k
        }
        None => usize::MAX,
    };
    let longest = histories.iter().map(|h| h.values.len()).max().unwrap_or(0);
    for back in 0..fresh.min(longest) {
        for (hi, h) in histories.iter_mut().enumerate() {
            let n = h.values.len();
            if back < n {
                h.values[n - 1 - back] = point(back, hi).unwrap_or(f32::NAN);
            }
        }
    }
}

/// Index of the computed channel `name` in `order`.
pub fn computed_index(order: &[(String, Expr)], name: &str) -> Option<usize> {
    order.iter().position(|(n, _)| n == name)
}

/// Evaluates the computed channels of `order` (as given by
/// [`CompiledWidget::order`](crate::CompiledWidget::order)) into `out`, in
/// order. A formula reads an earlier computed channel from `out` and every
/// other source from `leaf`. Stops at the shorter of `order` and `out`.
pub fn eval_in_order(
    order: &[(String, Expr)],
    leaf: &dyn Fn(&Source) -> Option<f32>,
    out: &mut [Option<f32>],
) {
    for i in 0..order.len().min(out.len()) {
        let (done, rest) = out.split_at_mut(i);
        let done: &[Option<f32>] = done;
        rest[0] = order[i].1.eval(&|s: &Source| match s {
            Source::Computed(name) => {
                let k = order[..i].iter().position(|(n, _)| n == name)?;
                done[k]
            }
            other => leaf(other),
        });
    }
}

/// The value of the computed channel `name` from `values`, which hold the
/// channels of `order` in the same order (see [`eval_in_order`]).
pub fn computed_value(order: &[(String, Expr)], values: &[Option<f32>], name: &str) -> Option<f32> {
    let i = computed_index(order, name)?;
    values.get(i).copied().flatten()
}

impl Source {
    /// The name of the channel that serves this source in `game`, whose
    /// [`GameDecoder::common_channel`](tl_analysis::GameDecoder::common_channel)
    /// is `common`. `None` for sources no channel can serve: timing values,
    /// computed channels, other games' channels and common channels the game
    /// does not map. The name may still be missing from a channel list.
    pub fn channel_name<'a>(
        &'a self,
        game: &str,
        common: &dyn Fn(CommonChannel) -> Option<&'static str>,
    ) -> Option<&'a str> {
        match self {
            Self::Common(c) => common(*c),
            Self::Channel { game: g, name } if g == game => Some(name.as_str()),
            Self::Channel { .. } | Self::Computed(_) | Self::Timing(_) => None,
        }
    }

    /// The channel of `channels` that serves this source in `game`, found by
    /// [`Source::channel_name`]. `None` when there is no such name or it is
    /// not in `channels`.
    pub fn find_channel<'c>(
        &self,
        game: &str,
        common: &dyn Fn(CommonChannel) -> Option<&'static str>,
        channels: &'c [Channel],
    ) -> Option<&'c Channel> {
        let name = self.channel_name(game, common)?;
        channels.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
mod tests {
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
}
