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
mod tests {
    use std::collections::HashMap;

    use tl_analysis::ValueKind;
    use tl_widgets::{Align, Computed, Element, GraphLine, Rgb};

    use super::*;
    use crate::source::LiveState;

    /// Pages "a" (throttle, brake) and "b" (speed, rpm), all f32.
    struct Fake {
        pages: HashMap<&'static str, Vec<u8>>,
        reads: HashMap<String, usize>,
        failing: Vec<&'static str>,
    }

    impl Fake {
        fn new() -> Self {
            let mut f = Fake {
                pages: HashMap::new(),
                reads: HashMap::new(),
                failing: Vec::new(),
            };
            f.set("a", 0, 0.0);
            f.set("a", 4, 0.0);
            f.set("b", 0, 0.0);
            f.set("b", 4, 0.0);
            f
        }

        fn set(&mut self, page: &'static str, offset: usize, v: f32) {
            let p = self.pages.entry(page).or_default();
            p.resize(8, 0);
            p[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
        }

        fn reads(&self, page: &str) -> usize {
            self.reads.get(page).copied().unwrap_or(0)
        }
    }

    impl LiveSource for Fake {
        fn game_id(&self) -> &'static str {
            "acr"
        }
        fn attach(&mut self) -> std::io::Result<bool> {
            Ok(true)
        }
        fn detach(&mut self) {}
        fn is_attached(&self) -> bool {
            true
        }
        fn alive(&mut self) -> bool {
            true
        }
        fn poll(&mut self, _now: f64) -> LiveState {
            LiveState::default()
        }
        fn track(&mut self) -> Option<String> {
            None
        }
        fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool {
            *self.reads.entry(page.to_string()).or_default() += 1;
            if self.failing.contains(&page) {
                return false;
            }
            match self.pages.get(page) {
                Some(p) => {
                    buf.clear();
                    buf.extend_from_slice(p);
                    true
                }
                None => false,
            }
        }
    }

    fn channel(page: &'static str, name: &str, offset: usize) -> Channel {
        Channel {
            page,
            group: "g",
            name: name.into(),
            offset,
            kind: ValueKind::F32,
            unit: "",
            scale: 1.0,
            add: 0.0,
        }
    }

    fn channels() -> Vec<Channel> {
        vec![
            channel("a", "Gas", 0),
            channel("a", "Stop", 4),
            channel("b", "Kmh", 0),
            channel("b", "Revs", 4),
        ]
    }

    fn common(c: CommonChannel) -> Option<&'static str> {
        match c {
            CommonChannel::Throttle => Some("Gas"),
            CommonChannel::Brake => Some("Stop"),
            CommonChannel::Speed => Some("Kmh"),
            CommonChannel::Rpm => Some("Revs"),
            _ => None,
        }
    }

    fn value(source: Source) -> Element {
        Element {
            rect: Default::default(),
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

    fn graph(source: Source, seconds: f32) -> Element {
        Element {
            rect: Default::default(),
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

    fn widget(id: u32, computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
        Widget {
            id,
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

    fn com(c: CommonChannel) -> Source {
        Source::Common(c)
    }

    fn comp(n: &str) -> Source {
        Source::Computed(n.into())
    }

    fn needs(widgets: &[Widget], hz: f32) -> LiveValues {
        needs_with(widgets, hz, &channels(), &common)
    }

    fn needs_with(
        widgets: &[Widget],
        hz: f32,
        channels: &[Channel],
        common: &dyn Fn(CommonChannel) -> Option<&'static str>,
    ) -> LiveValues {
        let compiled: Vec<CompiledWidget> = widgets
            .iter()
            .map(|w| {
                let (c, errors) = w.compile();
                assert!(errors.is_empty(), "{errors:?}");
                c
            })
            .collect();
        let pairs: Vec<(&Widget, &CompiledWidget)> = widgets.iter().zip(&compiled).collect();
        let mut v = LiveValues::new();
        v.set_needs("acr", channels, common, &pairs, hz);
        v
    }

    /// A game that publishes the steering lock as "Lock" on page "c".
    fn lock_game() -> (Vec<Channel>, impl Fn(CommonChannel) -> Option<&'static str>) {
        let mut ch = channels();
        ch.push(channel("c", "Lock", 0));
        let map = |c: CommonChannel| match c {
            CommonChannel::SteeringLock => Some("Lock"),
            other => common(other),
        };
        (ch, map)
    }

    const LOCK: CommonChannel = CommonChannel::SteeringLock;

    #[test]
    fn fallback_fills_an_unmapped_channel() {
        let w = widget(
            1,
            &[("half", "steering_lock / 2")],
            vec![value(com(LOCK)), value(comp("half")), graph(com(LOCK), 0.2)],
        );
        // `common` does not map the lock: only the fallback can give it.
        let mut v = needs(&[w], 20.0);
        let mut src = Fake::new();
        assert_eq!(v.needed_pages().count(), 0);
        // No fallback yet: no page and nothing to update.
        assert!(!v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), None);

        v.set_fallback(LOCK, Some(900.0));
        for _ in 0..6 {
            assert!(v.update(&mut src));
        }
        assert_eq!(src.reads("a") + src.reads("b") + src.reads("c"), 0);
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        assert_eq!(v.for_widget(1).get(&com(LOCK)), Some(900.0));
        assert_eq!(v.for_widget(1).get(&comp("half")), Some(450.0));
        assert_eq!(v.history(&com(LOCK)), [900.0; 4]);

        // Removing it gives nothing again.
        v.set_fallback(LOCK, None);
        assert!(!v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), None);
        assert_eq!(v.for_widget(1).get(&comp("half")), None);
    }

    #[test]
    fn telemetry_wins_over_the_fallback_unless_missing_or_zero() {
        let (ch, map) = lock_game();
        let w = widget(
            1,
            &[("half", "steering_lock / 2")],
            vec![value(com(LOCK)), value(comp("half"))],
        );
        let mut v = needs_with(&[w], 20.0, &ch, &map);
        assert_eq!(v.needed_pages().collect::<Vec<_>>(), ["c"]);
        v.set_fallback(LOCK, Some(900.0));
        let mut src = Fake::new();

        // The game's value wins.
        src.set("c", 0, 480.0);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), Some(480.0));
        assert_eq!(v.for_widget(1).get(&comp("half")), Some(240.0));

        // The game says 0: unknown, so the fallback.
        src.set("c", 0, 0.0);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        assert_eq!(v.for_widget(1).get(&comp("half")), Some(450.0));

        // NaN and negative values too.
        src.set("c", 0, f32::NAN);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        src.set("c", 0, -5.0);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), Some(900.0));

        // The page cannot be read: the fallback is the value of this tick.
        src.set("c", 0, 480.0);
        src.failing.push("c");
        v.update(&mut src);
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        src.failing.clear();

        // Without a fallback a 0 stays 0 and a missing value stays missing.
        v.set_fallback(LOCK, None);
        src.set("c", 0, 0.0);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(LOCK)), Some(0.0));
        src.failing.push("c");
        v.update(&mut src);
        assert_eq!(v.get(&com(LOCK)), None);
    }

    #[test]
    fn fallback_applies_to_graph_history_and_survives_set_needs() {
        let (ch, map) = lock_game();
        let w = widget(1, &[], vec![graph(com(LOCK), 0.2)]);
        let mut v = needs_with(std::slice::from_ref(&w), 20.0, &ch, &map);
        v.set_fallback(LOCK, Some(900.0));
        let mut src = Fake::new();
        src.set("c", 0, 480.0);
        v.update(&mut src);
        src.set("c", 0, 0.0);
        v.update(&mut src);
        v.update(&mut src);
        assert_eq!(v.history(&com(LOCK)), [480.0, 900.0, 900.0]);

        // New needs keep the fallback.
        let (c, _) = w.compile();
        v.set_needs("acr", &ch, &map, &[(&w, &c)], 20.0);
        v.update(&mut src);
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        v.clear();
        v.set_needs("acr", &ch, &map, &[(&w, &c)], 20.0);
        v.update(&mut src);
        assert_eq!(v.get(&com(LOCK)), Some(900.0));
        // A fallback of another channel does not leak into this one.
        v.set_fallback(LOCK, None);
        v.set_fallback(CommonChannel::Speed, Some(1.0));
        v.update(&mut src);
        assert_eq!(v.get(&com(LOCK)), Some(0.0));
    }

    #[test]
    fn timing_only_widget_reads_no_page() {
        use tl_widgets::TimingValue as T;
        let timing = |t| Source::Timing(t);
        let w = widget(
            1,
            &[("sum", "run_time + delta")],
            vec![
                value(timing(T::Delta)),
                value(timing(T::Reference)),
                value(comp("sum")),
                graph(timing(T::RunTime), 0.2),
            ],
        );
        let mut v = needs(&[w], 20.0);
        assert_eq!(v.needed_pages().count(), 0);
        let mut src = Fake::new();
        // Nothing set yet: values are missing but the update still runs.
        assert!(v.update(&mut src));
        assert_eq!(v.get(&timing(T::Delta)), None);
        for i in 0..6 {
            v.set_timing(TimingSnapshot {
                delta: Some(-0.5),
                predicted: None,
                run_time: Some(10.0 + i as f32),
                reference: Some(120.0),
            });
            assert!(v.update(&mut src));
        }
        assert_eq!(src.reads("a") + src.reads("b"), 0);
        assert_eq!(v.get(&timing(T::Delta)), Some(-0.5));
        assert_eq!(v.get(&timing(T::Reference)), Some(120.0));
        assert_eq!(v.get(&timing(T::Predicted)), None);
        assert_eq!(v.for_widget(1).get(&comp("sum")), Some(14.5));
        // History: 0.2 s at 20 Hz keeps 4 values; the first update pushed NaN.
        let h = v.history(&timing(T::RunTime));
        assert_eq!(h, [12.0, 13.0, 14.0, 15.0]);
    }

    #[test]
    fn timing_with_failing_page_still_updates() {
        use tl_widgets::TimingValue as T;
        let w = widget(
            1,
            &[],
            vec![
                value(com(CommonChannel::Throttle)),
                value(Source::Timing(T::Delta)),
            ],
        );
        let mut v = needs(&[w], 20.0);
        let mut src = Fake::new();
        src.failing.push("a");
        v.set_timing(TimingSnapshot {
            delta: Some(1.0),
            ..TimingSnapshot::default()
        });
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(CommonChannel::Throttle)), None);
        assert_eq!(v.get(&Source::Timing(T::Delta)), Some(1.0));
    }

    #[test]
    fn reads_only_the_needed_pages() {
        let w = widget(
            1,
            &[],
            vec![
                value(com(CommonChannel::Throttle)),
                value(com(CommonChannel::Brake)),
            ],
        );
        let mut v = needs(&[w], 20.0);
        assert_eq!(v.needed_pages().collect::<Vec<_>>(), ["a"]);

        let mut src = Fake::new();
        src.set("a", 0, 0.5);
        src.set("a", 4, 0.25);
        assert!(v.update(&mut src));
        assert!(v.update(&mut src));
        assert_eq!(src.reads("a"), 2);
        assert_eq!(src.reads("b"), 0);
        assert_eq!(v.get(&com(CommonChannel::Throttle)), Some(0.5));
        assert_eq!(v.get(&com(CommonChannel::Brake)), Some(0.25));
        // Not needed, so not known.
        assert_eq!(v.get(&com(CommonChannel::Speed)), None);
    }

    #[test]
    fn channels_of_the_running_game_only() {
        let own = Source::Channel {
            game: "acr".into(),
            name: "Revs".into(),
        };
        let other = Source::Channel {
            game: "lmu".into(),
            name: "Revs".into(),
        };
        let unknown = Source::Channel {
            game: "acr".into(),
            name: "Nope".into(),
        };
        let w = widget(
            1,
            &[],
            vec![
                value(own.clone()),
                value(other.clone()),
                value(unknown.clone()),
                value(Source::Timing(tl_widgets::TimingValue::Delta)),
                value(com(CommonChannel::Fuel)),
            ],
        );
        let mut v = needs(&[w], 20.0);
        let mut src = Fake::new();
        src.set("b", 4, 7000.0);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&own), Some(7000.0));
        assert_eq!(v.get(&other), None);
        assert_eq!(v.get(&unknown), None);
        // No timing numbers were set.
        assert_eq!(v.get(&Source::Timing(tl_widgets::TimingValue::Delta)), None);
        assert_eq!(v.get(&com(CommonChannel::Fuel)), None);
        assert_eq!(src.reads("a"), 0);
    }

    #[test]
    fn computed_channels_use_mapped_names() {
        let w = widget(
            1,
            &[("balance", "throttle - brake"), ("ms", "speed / 3.6")],
            vec![value(comp("balance")), value(comp("ms"))],
        );
        let mut v = needs(&[w], 20.0);
        let mut pages: Vec<_> = v.needed_pages().collect();
        pages.sort();
        assert_eq!(pages, ["a", "b"]);

        let mut src = Fake::new();
        src.set("a", 0, 80.0);
        src.set("a", 4, 30.0);
        src.set("b", 0, 72.0);
        assert!(v.update(&mut src));
        let w = v.for_widget(1);
        assert_eq!(w.get(&comp("balance")), Some(50.0));
        assert_eq!(w.get(&comp("ms")), Some(20.0));
        assert_eq!(w.get(&comp("other")), None);
        // Leaves are visible through the widget view too.
        assert_eq!(w.get(&com(CommonChannel::Speed)), Some(72.0));
        // The plain view has no widget.
        assert_eq!(v.get(&comp("balance")), None);
        assert_eq!(v.for_widget(9).get(&comp("balance")), None);
    }

    #[test]
    fn computed_chain_and_per_widget_names() {
        let w1 = widget(
            1,
            &[("c", "b * 2"), ("b", "a + 1"), ("a", "throttle")],
            vec![value(comp("c"))],
        );
        // Same names, other formulas.
        let w2 = widget(2, &[("c", "brake"), ("a", "1")], vec![value(comp("c"))]);
        let mut v = needs(&[w1, w2], 20.0);
        let mut src = Fake::new();
        src.set("a", 0, 10.0);
        src.set("a", 4, 3.0);
        assert!(v.update(&mut src));
        assert_eq!(v.for_widget(1).get(&comp("c")), Some(22.0));
        assert_eq!(v.for_widget(1).get(&comp("a")), Some(10.0));
        assert_eq!(v.for_widget(2).get(&comp("c")), Some(3.0));
        assert_eq!(v.for_widget(2).get(&comp("a")), Some(1.0));
        // One read per page even with two widgets.
        assert_eq!(src.reads("a"), 1);
    }

    #[test]
    fn nan_gives_none() {
        let w = widget(1, &[("x", "throttle + 1")], vec![value(comp("x"))]);
        let mut v = needs(&[w], 20.0);
        let mut src = Fake::new();
        src.set("a", 0, f32::NAN);
        assert!(v.update(&mut src));
        assert_eq!(v.get(&com(CommonChannel::Throttle)), None);
        assert_eq!(v.for_widget(1).get(&comp("x")), None);
    }

    #[test]
    fn history_grows_then_wraps_oldest_first() {
        // 1.5 s at 2 Hz: three values.
        let w = widget(1, &[], vec![graph(com(CommonChannel::Throttle), 1.5)]);
        let mut v = needs(&[w], 2.0);
        let mut src = Fake::new();
        let t = com(CommonChannel::Throttle);
        assert!(v.history(&t).is_empty());
        let mut seen = Vec::new();
        for i in 1..=5 {
            src.set("a", 0, i as f32);
            assert!(v.update(&mut src));
            seen.push(v.history(&t).to_vec());
        }
        assert_eq!(seen[0], [1.0]);
        assert_eq!(seen[1], [1.0, 2.0]);
        assert_eq!(seen[2], [1.0, 2.0, 3.0]);
        assert_eq!(seen[3], [2.0, 3.0, 4.0]);
        assert_eq!(seen[4], [3.0, 4.0, 5.0]);
        // Sources not used by a graph keep nothing.
        let w = widget(1, &[], vec![value(com(CommonChannel::Throttle))]);
        let mut v = needs(&[w], 2.0);
        assert!(v.update(&mut src));
        assert!(v.history(&t).is_empty());
    }

    #[test]
    fn history_of_computed_channels_and_limits() {
        let w = widget(
            1,
            &[("x", "throttle * 2")],
            vec![
                graph(comp("x"), 1.0),
                graph(com(CommonChannel::Brake), 1000.0),
            ],
        );
        let mut v = needs(&[w], 10.0);
        let mut src = Fake::new();
        for i in 1..=3 {
            src.set("a", 0, i as f32);
            v.update(&mut src);
        }
        assert_eq!(v.for_widget(1).history(&comp("x")), [2.0, 4.0, 6.0]);
        assert!(v.history(&comp("x")).is_empty());
        // Capacity is limited.
        for _ in 0..(MAX_HISTORY + 10) {
            v.update(&mut src);
        }
        assert_eq!(v.history(&com(CommonChannel::Brake)).len(), MAX_HISTORY);

        // Tiny and odd inputs still keep two values.
        let w = widget(1, &[], vec![graph(com(CommonChannel::Brake), 0.0)]);
        let mut v = needs(&[w], f32::NAN);
        for _ in 0..5 {
            v.update(&mut src);
        }
        assert_eq!(v.history(&com(CommonChannel::Brake)).len(), 2);
    }

    #[test]
    fn failed_page_gives_none_and_a_gap() {
        let w = widget(
            1,
            &[("both", "throttle + speed"), ("only_a", "throttle")],
            vec![
                value(comp("both")),
                value(comp("only_a")),
                graph(com(CommonChannel::Speed), 10.0),
            ],
        );
        let mut v = needs(&[w], 10.0);
        let mut src = Fake::new();
        src.set("a", 0, 1.0);
        src.set("b", 0, 2.0);
        assert!(v.update(&mut src));
        assert_eq!(v.for_widget(1).get(&comp("both")), Some(3.0));

        src.failing.push("b");
        assert!(v.update(&mut src));
        let w = v.for_widget(1);
        assert_eq!(v.get(&com(CommonChannel::Speed)), None);
        assert_eq!(w.get(&comp("both")), None);
        assert_eq!(w.get(&comp("only_a")), Some(1.0));
        let h = v.history(&com(CommonChannel::Speed));
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], 2.0);
        assert!(h[1].is_nan());

        // Everything fails: false, all None, no history pushed.
        src.failing.push("a");
        assert!(!v.update(&mut src));
        assert_eq!(v.get(&com(CommonChannel::Throttle)), None);
        assert_eq!(v.for_widget(1).get(&comp("only_a")), None);
        assert_eq!(v.history(&com(CommonChannel::Speed)).len(), 2);

        // The page recovers.
        src.failing.clear();
        assert!(v.update(&mut src));
        assert_eq!(v.for_widget(1).get(&comp("both")), Some(3.0));
    }

    #[test]
    fn clear_needs_nothing() {
        let w = widget(1, &[], vec![value(com(CommonChannel::Throttle))]);
        let mut v = needs(&[w], 20.0);
        let mut src = Fake::new();
        assert!(v.update(&mut src));
        v.clear();
        assert_eq!(v.needed_pages().count(), 0);
        assert!(!v.update(&mut src));
        assert_eq!(src.reads("a"), 1);
        assert_eq!(v.get(&com(CommonChannel::Throttle)), None);

        // No widgets at all.
        v.set_needs("acr", &channels(), &common, &[], 20.0);
        assert!(!v.update(&mut src));
        assert_eq!(src.reads("a"), 1);
    }

    #[test]
    fn set_needs_replaces_earlier_needs() {
        let a = widget(1, &[], vec![value(com(CommonChannel::Throttle))]);
        let mut v = needs(&[a], 20.0);
        let b = widget(2, &[], vec![value(com(CommonChannel::Speed))]);
        let (c, _) = b.compile();
        v.set_needs("acr", &channels(), &common, &[(&b, &c)], 20.0);
        assert_eq!(v.needed_pages().collect::<Vec<_>>(), ["b"]);
        let mut src = Fake::new();
        assert!(v.update(&mut src));
        assert_eq!(src.reads("a"), 0);
    }
}
