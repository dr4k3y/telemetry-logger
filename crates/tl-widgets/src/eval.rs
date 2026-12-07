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
mod tests;
