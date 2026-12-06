//! Current values and short histories of the sources overlay widgets use.
//!
//! [`LiveValues::set_needs`] looks at the enabled widgets once (when settings
//! or the running game change) and works out which raw pages, channels and
//! computed channels are needed. After that [`LiveValues::update`] runs once
//! per tick: it reads only the needed pages into reused buffers, decodes the
//! leaf channels, evaluates the computed channels and pushes graph history.
//! Nothing is allocated per tick.
//!
//! # Reading values
//!
//! Computed channels belong to one widget: two widgets may both have a
//! computed channel `balance` with different formulas. So the values a widget
//! builder gets come from [`LiveValues::for_widget`], which answers
//! [`Source::Computed`] for that widget. [`LiveValues`] itself implements
//! [`Values`] too, but has no widget, so computed sources give `None` there.
//!
//! # Missing data
//!
//! A value is `None` when its source is not resolved (unknown channel, a
//! channel of another game), when its page could not be read this tick, when it decodes to NaN, or when a
//! formula gives no result. Values are never kept from an earlier tick: a
//! failed read gives `None` straight away.
//!
//! # Fallbacks
//!
//! [`LiveValues::set_fallback`] gives a [`CommonChannel`] a value for games
//! that do not publish it (the steering lock of a car from the user's table).
//! It is used when the channel is unmapped in the running game, or its
//! decoded value is missing, not finite or <= 0. It is meant for channels
//! where 0 means "unknown", like the steering lock; do not use it for a
//! channel where 0 is a real reading. The resolved value is what leaves,
//! computed channels and graph history all see. A fallback is not a need
//! of its own, but an unmapped channel with a fallback needs no page, so a
//! widget using only it still updates.
//!
//! # History
//!
//! Only sources used by graph elements keep history. It holds
//! `ceil(seconds * tick_hz)` values (at least 2, at most [`MAX_HISTORY`]) and
//! gets one entry per successful update. A tick where the source has no value
//! pushes `NaN`, so the time axis stays even: treat NaN as a gap. A failed
//! update (no page could be read) pushes nothing.
//!
//! # Timing values
//!
//! [`Source::Timing`] sources need no page. The app hands the current numbers
//! to [`LiveValues::set_timing`] before each [`LiveValues::update`]; timing
//! leaves take them like any other leaf, so computed channels and history
//! work with them. A widget that only uses timing values reads no page.

use tl_analysis::{Channel, CommonChannel};
use tl_widgets::{CompiledWidget, ElementKind, Expr, Source, TimingValue, Values, Widget};

use crate::source::LiveSource;

/// Most values one history keeps.
pub const MAX_HISTORY: usize = 1800;

/// Fewest values one history keeps.
const MIN_HISTORY: usize = 2;

/// Fixed-size history that always hands out one contiguous slice.
///
/// Every value is stored twice, at `i` and `i + cap`, so the newest `len`
/// values are always one slice of the double-length buffer. This costs twice
/// the memory (a few kilobytes) and avoids both rotating a scratch buffer and
/// any allocation per tick.
struct Ring {
    buf: Vec<f32>,
    cap: usize,
    /// Index of the next write, in `0..cap`.
    head: usize,
    len: usize,
}

impl Ring {
    fn new(cap: usize) -> Self {
        Self {
            buf: vec![0.0; cap * 2],
            cap,
            head: 0,
            len: 0,
        }
    }

    fn push(&mut self, v: f32) {
        self.buf[self.head] = v;
        self.buf[self.head + self.cap] = v;
        self.head = (self.head + 1) % self.cap;
        self.len = (self.len + 1).min(self.cap);
    }

    /// Oldest value first.
    fn slice(&self) -> &[f32] {
        let start = (self.head + self.cap - self.len) % self.cap;
        &self.buf[start..start + self.len]
    }
}

/// Makes sure `ring` can hold `seconds` of history at `tick_hz`.
fn want_history(ring: &mut Option<Ring>, seconds: f32, tick_hz: f32) {
    let cap = ((seconds * tick_hz).ceil().max(MIN_HISTORY as f32)).min(MAX_HISTORY as f32) as usize;
    if ring.as_ref().is_none_or(|r| r.cap < cap) {
        *ring = Some(Ring::new(cap));
    }
}

fn push_history(ring: &mut Option<Ring>, v: Option<f32>) {
    if let Some(r) = ring {
        r.push(v.unwrap_or(f32::NAN));
    }
}

/// The timing numbers of the current run, in seconds. See
/// [`LiveValues::set_timing`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TimingSnapshot {
    /// Time lost (+) or gained (-) against the reference.
    pub delta: Option<f32>,
    /// Predicted time of the run.
    pub predicted: Option<f32>,
    /// Time of the current run so far.
    pub run_time: Option<f32>,
    /// Time of the reference.
    pub reference: Option<f32>,
}

impl TimingSnapshot {
    fn get(&self, t: TimingValue) -> Option<f32> {
        let v = match t {
            TimingValue::Delta => self.delta,
            TimingValue::Predicted => self.predicted,
            TimingValue::RunTime => self.run_time,
            TimingValue::Reference => self.reference,
        };
        v.filter(|v| !v.is_nan())
    }
}

struct PageBuf {
    name: String,
    buf: Vec<u8>,
    ok: bool,
}

/// A source that is read directly from a page (or has no data at all).
struct Leaf {
    source: Source,
    /// Index into `pages` and the channel to decode; `None` when the source
    /// does not resolve.
    decode: Option<(usize, Channel)>,
    value: Option<f32>,
    history: Option<Ring>,
}

struct ComputedState {
    name: String,
    expr: Expr,
    value: Option<f32>,
    history: Option<Ring>,
}

struct WidgetState {
    id: u32,
    computed: Vec<ComputedState>,
}

/// Values of the sources the enabled widgets need. See the module docs.
#[derive(Default)]
pub struct LiveValues {
    game: String,
    pages: Vec<PageBuf>,
    leaves: Vec<Leaf>,
    widgets: Vec<WidgetState>,
    timing: TimingSnapshot,
    /// Some leaf is a timing source.
    has_timing: bool,
    /// Fallback values by common channel; see [`LiveValues::set_fallback`].
    /// Not part of the needs: [`LiveValues::set_needs`] and
    /// [`LiveValues::clear`] keep it.
    fallbacks: Vec<(CommonChannel, f32)>,
}

/// The decoded value, or the fallback when there is no usable decoded value.
fn resolved(
    source: &Source,
    decoded: Option<f32>,
    fallbacks: &[(CommonChannel, f32)],
) -> Option<f32> {
    let Source::Common(c) = source else {
        return decoded;
    };
    if decoded.is_some_and(|v| v.is_finite() && v > 0.0) {
        return decoded;
    }
    match fallbacks.iter().find(|(f, _)| f == c) {
        Some((_, v)) => Some(*v),
        None => decoded,
    }
}

impl LiveValues {
    pub fn new() -> Self {
        Self::default()
    }

    /// Works out what the widgets need. Call it when the settings or the
    /// running game change, not per tick; it allocates and drops all values.
    ///
    /// - `game` is the running game's id.
    /// - `channels` is [`tl_analysis::GameDecoder::live_channels`] of that game.
    /// - `common` is [`tl_analysis::GameDecoder::common_channel`] of that game.
    /// - `widgets` are the enabled widgets shown for this game with their
    ///   compiled formulas.
    /// - `tick_hz` is the expected number of updates per second; it sets the
    ///   length of graph histories.
    ///
    /// A [`Source::Channel`] of another game and an unknown channel name
    /// resolve to nothing and always give `None`. A [`Source::Timing`] is
    /// filled from [`LiveValues::set_timing`].
    pub fn set_needs(
        &mut self,
        game: &str,
        channels: &[Channel],
        common: &dyn Fn(CommonChannel) -> Option<&'static str>,
        widgets: &[(&Widget, &CompiledWidget)],
        tick_hz: f32,
    ) {
        self.clear();
        self.game.push_str(game);

        for (widget, compiled) in widgets {
            for source in compiled.leaf_sources(widget) {
                if self.leaves.iter().any(|l| l.source == source) {
                    continue;
                }
                self.has_timing |= matches!(source, Source::Timing(_));
                let decode = self.resolve(&source, channels, common);
                self.leaves.push(Leaf {
                    source,
                    decode,
                    value: None,
                    history: None,
                });
            }

            let mut state = WidgetState {
                id: widget.id,
                computed: compiled
                    .order()
                    .iter()
                    .map(|(name, expr)| ComputedState {
                        name: name.clone(),
                        expr: expr.clone(),
                        value: None,
                        history: None,
                    })
                    .collect(),
            };
            for element in &widget.elements {
                let ElementKind::Graph {
                    sources, seconds, ..
                } = &element.kind
                else {
                    continue;
                };
                for line in sources {
                    match &line.source {
                        Source::Computed(name) => {
                            if let Some(c) = state.computed.iter_mut().find(|c| &c.name == name) {
                                want_history(&mut c.history, *seconds, tick_hz);
                            }
                        }
                        other => {
                            if let Some(l) = self.leaves.iter_mut().find(|l| &l.source == other) {
                                want_history(&mut l.history, *seconds, tick_hz);
                            }
                        }
                    }
                }
            }
            self.widgets.push(state);
        }
    }

    fn resolve(
        &mut self,
        source: &Source,
        channels: &[Channel],
        common: &dyn Fn(CommonChannel) -> Option<&'static str>,
    ) -> Option<(usize, Channel)> {
        let name = match source {
            Source::Common(c) => common(*c)?,
            Source::Channel { game, name } if *game == self.game => name.as_str(),
            // Computed channels are not leaves; timing values need no page.
            _ => return None,
        };
        let channel = channels.iter().find(|c| c.name == name)?;
        let page = match self.pages.iter().position(|p| p.name == channel.page) {
            Some(i) => i,
            None => {
                self.pages.push(PageBuf {
                    name: channel.page.to_string(),
                    buf: Vec::new(),
                    ok: false,
                });
                self.pages.len() - 1
            }
        };
        Some((page, channel.clone()))
    }

    /// Sets (or with `None` removes) the value to use for `c` when the game
    /// does not give one. Call it when the session or the settings change,
    /// not per tick; it takes effect from the next [`LiveValues::update`].
    ///
    /// The fallback replaces the channel when it is unmapped in the running
    /// game, or its decoded value is missing, NaN, infinite or <= 0. That
    /// last rule suits channels where 0 means "unknown", like
    /// [`CommonChannel::SteeringLock`]; do not use a fallback for a channel
    /// where 0 is a valid reading. A value that is not finite is ignored
    /// like `None`.
    ///
    /// The fallback survives [`LiveValues::set_needs`] and
    /// [`LiveValues::clear`]: it describes the car, not the widgets, and the
    /// caller removes it when the game is gone.
    pub fn set_fallback(&mut self, c: CommonChannel, v: Option<f32>) {
        let v = v.filter(|v| v.is_finite());
        match (self.fallbacks.iter().position(|(f, _)| *f == c), v) {
            (Some(i), Some(v)) => self.fallbacks[i].1 = v,
            (Some(i), None) => {
                self.fallbacks.swap_remove(i);
            }
            (None, Some(v)) => self.fallbacks.push((c, v)),
            (None, None) => {}
        }
    }

    /// Forget all needs: nothing is read and every value is `None`. Keeps
    /// the fallbacks, see [`LiveValues::set_fallback`].
    pub fn clear(&mut self) {
        self.game.clear();
        self.pages.clear();
        self.leaves.clear();
        self.widgets.clear();
        self.has_timing = false;
    }

    /// Sets the timing numbers the next [`LiveValues::update`] uses. Call it
    /// before `update` each tick.
    pub fn set_timing(&mut self, t: TimingSnapshot) {
        self.timing = t;
    }

    /// Names of the raw pages [`LiveValues::update`] reads.
    pub fn needed_pages(&self) -> impl Iterator<Item = &str> {
        self.pages.iter().map(|p| p.name.as_str())
    }

    /// Reads every needed page once, decodes the leaf channels, evaluates the
    /// computed channels of each widget in order and pushes graph history.
    ///
    /// Returns false when there was nothing to update: no page is needed and
    /// no timing source is used, or every page read failed and no timing
    /// source is used. Then no history is pushed. Timing sources need no
    /// page, so with one in use this always returns true. When some pages
    /// fail, the values that depend on them are `None` and the rest are
    /// updated.
    pub fn update(&mut self, src: &mut dyn LiveSource) -> bool {
        let mut any = false;
        for p in &mut self.pages {
            p.ok = src.read_page(&p.name, &mut p.buf);
            any |= p.ok;
        }
        let mut any = any || self.has_timing;

        for leaf in &mut self.leaves {
            let decoded = match (&leaf.source, &leaf.decode) {
                (Source::Timing(t), _) => self.timing.get(*t),
                (_, Some((page, channel))) if self.pages[*page].ok => {
                    let v = channel.value(&self.pages[*page].buf);
                    (!v.is_nan()).then_some(v)
                }
                _ => None,
            };
            leaf.value = resolved(&leaf.source, decoded, &self.fallbacks);
            // An unmapped channel with a fallback needs no page.
            any |= leaf.decode.is_none()
                && leaf.value.is_some()
                && matches!(leaf.source, Source::Common(_));
        }

        for w in &mut self.widgets {
            for i in 0..w.computed.len() {
                let (done, rest) = w.computed.split_at(i);
                let leaves = &self.leaves;
                let value = rest[0].expr.eval(&|s: &Source| match s {
                    Source::Computed(n) => done.iter().find(|c| &c.name == n)?.value,
                    _ => leaves.iter().find(|l| &l.source == s)?.value,
                });
                w.computed[i].value = value;
            }
        }

        if any {
            for l in &mut self.leaves {
                push_history(&mut l.history, l.value);
            }
            for w in &mut self.widgets {
                for c in &mut w.computed {
                    push_history(&mut c.history, c.value);
                }
            }
        }
        any
    }

    /// The values as seen by the widget with this id: leaf sources as usual
    /// and [`Source::Computed`] from that widget's computed channels. An
    /// unknown id gives a view where computed sources have no value.
    pub fn for_widget(&self, id: u32) -> WidgetValues<'_> {
        WidgetValues {
            all: self,
            widget: self.widgets.iter().find(|w| w.id == id),
        }
    }

    fn leaf(&self, s: &Source) -> Option<&Leaf> {
        self.leaves.iter().find(|l| &l.source == s)
    }
}

impl Values for LiveValues {
    /// Leaf sources only; computed sources need [`LiveValues::for_widget`].
    fn get(&self, s: &Source) -> Option<f32> {
        self.leaf(s)?.value
    }

    fn history(&self, s: &Source) -> &[f32] {
        self.leaf(s)
            .and_then(|l| l.history.as_ref())
            .map_or(&[], Ring::slice)
    }
}

/// [`LiveValues`] as seen by one widget, from [`LiveValues::for_widget`].
pub struct WidgetValues<'a> {
    all: &'a LiveValues,
    widget: Option<&'a WidgetState>,
}

impl WidgetValues<'_> {
    fn computed(&self, name: &str) -> Option<&ComputedState> {
        self.widget?.computed.iter().find(|c| c.name == name)
    }
}

impl Values for WidgetValues<'_> {
    fn get(&self, s: &Source) -> Option<f32> {
        match s {
            Source::Computed(name) => self.computed(name)?.value,
            _ => self.all.get(s),
        }
    }

    fn history(&self, s: &Source) -> &[f32] {
        match s {
            Source::Computed(name) => self
                .computed(name)
                .and_then(|c| c.history.as_ref())
                .map_or(&[], Ring::slice),
            _ => self.all.history(s),
        }
    }
}

#[cfg(test)]
mod tests;
