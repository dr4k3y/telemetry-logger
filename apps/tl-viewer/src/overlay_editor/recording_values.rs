//! The values of one widget's sources in a recording, at a cursor time.
//!
//! [`RecordingValues`] answers the builder's [`Values`] questions from
//! decoded columns of one recording.

use tl_widgets::eval::{
    History, computed_index, computed_value, eval_in_order, graph_histories, history_of, time_back,
    update_histories, whole_steps,
};
use tl_widgets::{CompiledWidget, Source, Values, Widget};

/// Index of the frame whose time is nearest to `t` (the earlier one on a
/// tie). `None` without frames.
pub fn nearest_frame(frame_t: &[f64], t: f64) -> Option<usize> {
    let n = frame_t.len();
    if n == 0 {
        return None;
    }
    let i = frame_t.partition_point(|&x| x < t);
    Some(if i == 0 {
        0
    } else if i == n {
        n - 1
    } else if t - frame_t[i - 1] <= frame_t[i] - t {
        i - 1
    } else {
        i
    })
}

/// A decoded channel of the recording, by the name the channel list gives it.
struct Column {
    name: String,
    /// One value per frame; `None` until decoded.
    values: Option<Vec<f32>>,
}

/// A leaf source of the widget and the column that serves it.
struct Leaf {
    source: Source,
    /// Index into `RecordingValues::columns`, `None` when the recording has
    /// no channel for the source.
    column: Option<usize>,
}

/// Where the values of one history come from, found once in `set_widget`.
enum Slot {
    /// A leaf source: its column, if it has one.
    Column(Option<usize>),
    /// A computed channel: its place in the evaluation order, if it has one.
    Computed(Option<usize>),
}

/// The finite value of `column` at frame `f`.
fn column_value(columns: &[Column], column: Option<usize>, f: usize) -> Option<f32> {
    let values = columns.get(column?)?.values.as_ref()?;
    values.get(f).copied().filter(|v| v.is_finite())
}

/// Value of the leaf source `s` at frame `f`.
fn leaf_value(leaves: &[Leaf], columns: &[Column], s: &Source, f: usize) -> Option<f32> {
    let leaf = leaves.iter().find(|l| &l.source == s)?;
    column_value(columns, leaf.column, f)
}

/// The values of one widget's sources in a recording, at a cursor time.
///
/// Every source gets the value of the frame nearest to the cursor. Computed
/// channels are evaluated from those with the widget's own formulas. Graph
/// sources get the last `seconds` before the cursor, sampled at the widget's
/// redraw rate.
pub struct RecordingValues {
    frame_t: Vec<f64>,
    /// Channels seen so far, decoded or not. Only grows, so an index stays
    /// valid.
    columns: Vec<Column>,
    compiled: CompiledWidget,
    leaves: Vec<Leaf>,
    redraw_hz: u8,
    cursor: f64,
    /// Frame nearest to the cursor.
    frame: Option<usize>,
    /// Values of the computed channels at the cursor, in `compiled.order()`.
    computed: Vec<Option<f32>>,
    /// The same for another frame, while filling histories.
    scratch: Vec<Option<f32>>,
    histories: Vec<History>,
    /// One per history.
    slots: Vec<Slot>,
    /// The values must be made again for the cursor.
    stale: bool,
}

impl RecordingValues {
    /// Values for a recording whose frames are at `frame_t` (seconds,
    /// ascending). The cursor is at the first frame.
    pub fn new(frame_t: Vec<f64>) -> Self {
        let cursor = frame_t.first().copied().unwrap_or(0.0);
        Self {
            frame_t,
            columns: Vec::new(),
            compiled: CompiledWidget::default(),
            leaves: Vec::new(),
            redraw_hz: 1,
            cursor,
            frame: None,
            computed: Vec::new(),
            scratch: Vec::new(),
            histories: Vec::new(),
            slots: Vec::new(),
            stale: true,
        }
    }

    /// First and last frame time.
    pub fn span(&self) -> (f64, f64) {
        match (self.frame_t.first(), self.frame_t.last()) {
            (Some(&a), Some(&b)) => (a, b),
            _ => (0.0, 0.0),
        }
    }

    pub fn cursor(&self) -> f64 {
        self.cursor
    }

    /// Index of the column `name`; a new, undecoded one when it is not known.
    fn column_index(&mut self, name: String) -> usize {
        match self.columns.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                self.columns.push(Column { name, values: None });
                self.columns.len() - 1
            }
        }
    }

    /// Takes over a (changed) widget: finds its leaf sources, resolves each
    /// to a channel with `resolve` and then to a column, and sizes the
    /// histories. Decoded columns are kept.
    pub fn set_widget(&mut self, w: &Widget, resolve: &dyn Fn(&Source) -> Option<String>) {
        let (compiled, _errors) = w.compile();
        let mut leaves = Vec::new();
        for source in compiled.leaf_sources(w) {
            let column = resolve(&source).map(|name| self.column_index(name));
            leaves.push(Leaf { source, column });
        }
        let n = compiled.order().len();
        self.computed = vec![None; n];
        self.scratch = vec![None; n];
        self.redraw_hz = w.redraw_hz.max(1);
        self.histories = graph_histories(w, f32::from(self.redraw_hz));
        self.slots = self
            .histories
            .iter()
            .map(|h| match &h.source {
                Source::Computed(name) => Slot::Computed(computed_index(compiled.order(), name)),
                other => Slot::Column(
                    leaves
                        .iter()
                        .find(|l| &l.source == other)
                        .and_then(|l| l.column),
                ),
            })
            .collect();
        self.compiled = compiled;
        self.leaves = leaves;
        self.stale = true;
    }

    /// Channels the widget needs that have no decoded column yet.
    pub fn missing(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in &self.leaves {
            if let Some(c) = l.column.map(|i| &self.columns[i])
                && c.values.is_none()
                && !out.contains(&c.name)
            {
                out.push(c.name.clone());
            }
        }
        out
    }

    /// Leaf sources that have no channel in the recording.
    pub fn unresolved(&self) -> Vec<&Source> {
        self.leaves
            .iter()
            .filter(|l| l.column.is_none())
            .map(|l| &l.source)
            .collect()
    }

    /// Number of leaf sources the widget needs.
    pub fn leaf_count(&self) -> usize {
        self.leaves.len()
    }

    /// Stores a decoded column. Fails (and stores nothing) unless it has a
    /// value for every frame: the file may have changed on disk.
    pub fn insert_column(&mut self, name: String, values: Vec<f32>) -> bool {
        if values.len() != self.frame_t.len() {
            return false;
        }
        let i = self.column_index(name);
        self.columns[i].values = Some(values);
        self.stale = true;
        true
    }

    /// Moves the cursor to `t` (clamped to the recording) and makes the
    /// values and histories for it. Does nothing when nothing changed; does
    /// not allocate once the histories have their size.
    ///
    /// A move forward by whole samples (at the widget's redraw rate) keeps
    /// the older history values and makes only the new ones. Any other move,
    /// a new widget or a new column makes them all. The result is the same
    /// either way, up to which frame a history time right between two frames
    /// picks.
    pub fn set_cursor(&mut self, t: f64) {
        let (a, b) = self.span();
        let t = if t.is_nan() { a } else { t.clamp(a, b) };
        if !self.stale && t == self.cursor {
            return;
        }
        let hz = f64::from(self.redraw_hz);
        let steps = if self.stale {
            None
        } else {
            whole_steps(self.cursor, t, hz)
        };
        self.cursor = t;
        self.stale = false;
        self.frame = nearest_frame(&self.frame_t, t);
        let Self {
            frame_t,
            columns,
            compiled,
            leaves,
            computed,
            scratch,
            histories,
            slots,
            frame,
            ..
        } = self;
        let order = compiled.order();
        match *frame {
            Some(f) => eval_in_order(order, &|s| leaf_value(leaves, columns, s, f), computed),
            None => computed.fill(None),
        }
        // The `back` the frame below is for, and that frame.
        let mut at: (usize, Option<usize>) = (usize::MAX, None);
        // The frame whose computed channels are in `scratch`.
        let mut evaluated = None;
        update_histories(histories, steps, &mut |back, h| {
            if at.0 != back {
                // Nothing before the first frame.
                let ti = time_back(t, back, hz).max(a);
                at = (back, nearest_frame(frame_t, ti));
            }
            let f = at.1?;
            match &slots[h] {
                Slot::Column(c) => column_value(columns, *c, f),
                Slot::Computed(k) => {
                    if evaluated != Some(f) {
                        eval_in_order(order, &|s| leaf_value(leaves, columns, s, f), scratch);
                        evaluated = Some(f);
                    }
                    scratch[(*k)?]
                }
            }
        });
    }
}

impl Values for RecordingValues {
    fn get(&self, s: &Source) -> Option<f32> {
        let f = self.frame?;
        match s {
            Source::Computed(name) => computed_value(self.compiled.order(), &self.computed, name),
            other => leaf_value(&self.leaves, &self.columns, other, f),
        }
    }

    fn history(&self, s: &Source) -> &[f32] {
        history_of(&self.histories, s)
    }
}

#[cfg(test)]
mod tests {
    use tl_analysis::{Channel, CommonChannel, ValueKind};
    use tl_widgets::eval::{history_len, history_time};
    use tl_widgets::{Computed, Element, ElementKind, GraphLine, Rgb, TimingValue, URect};

    use super::*;

    /// The channel of `channels` that serves `source` in ACR, as
    /// `Loaded::set_widget` resolves it.
    fn resolve_leaf(source: &Source, channels: &[Channel]) -> Option<String> {
        source
            .find_channel("acr", &common, channels)
            .map(|c| c.name.clone())
    }

    fn common(c: CommonChannel) -> Option<&'static str> {
        match c {
            CommonChannel::Speed => Some("speed_kmh"),
            CommonChannel::Throttle => Some("gas"),
            CommonChannel::Brake => Some("brake"),
            CommonChannel::Rpm => Some("rpms"),
            // Mapped by the game, but not in the recording.
            CommonChannel::Fuel => Some("fuel_elsewhere"),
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

    fn com(c: CommonChannel) -> Source {
        Source::Common(c)
    }

    fn game_channel(game: &str, name: &str) -> Source {
        Source::Channel {
            game: game.into(),
            name: name.into(),
        }
    }

    #[test]
    fn leaves_resolve_to_channels_of_the_recording() {
        let channels = [
            channel("speed_kmh"),
            channel("gas"),
            channel("wheel_load FL"),
        ];
        let r = |s: &Source| resolve_leaf(s, &channels);
        // Common channels go through the game's mapping.
        assert_eq!(r(&com(CommonChannel::Speed)).as_deref(), Some("speed_kmh"));
        assert_eq!(r(&com(CommonChannel::Throttle)).as_deref(), Some("gas"));
        // Mapped, but not in the recording (another page).
        assert_eq!(r(&com(CommonChannel::Fuel)), None);
        // The game does not map it.
        assert_eq!(r(&com(CommonChannel::Steering)), None);
        // Game channels of the recording's game.
        assert_eq!(
            r(&game_channel("acr", "wheel_load FL")).as_deref(),
            Some("wheel_load FL")
        );
        // Another game, an unknown name, and sources no channel serves.
        assert_eq!(r(&game_channel("lmu", "wheel_load FL")), None);
        assert_eq!(r(&game_channel("acr", "no such channel")), None);
        assert_eq!(r(&Source::Computed("x".into())), None);
        assert_eq!(r(&Source::Timing(TimingValue::Delta)), None);
        // The name alone does not need the channel list.
        assert_eq!(
            com(CommonChannel::Fuel).channel_name("acr", &common),
            Some("fuel_elsewhere")
        );
    }

    #[test]
    fn the_nearest_frame_is_found() {
        let t = [1.0, 2.0, 4.0];
        assert_eq!(nearest_frame(&[], 1.0), None);
        assert_eq!(nearest_frame(&t, 0.0), Some(0));
        assert_eq!(nearest_frame(&t, 1.0), Some(0));
        assert_eq!(nearest_frame(&t, 1.4), Some(0));
        assert_eq!(nearest_frame(&t, 1.6), Some(1));
        // A tie takes the earlier frame.
        assert_eq!(nearest_frame(&t, 3.0), Some(1));
        assert_eq!(nearest_frame(&t, 3.1), Some(2));
        assert_eq!(nearest_frame(&t, 99.0), Some(2));
        assert_eq!(nearest_frame(&[5.0], 1.0), Some(0));
    }

    #[test]
    fn history_sizes_and_times() {
        // As `set_widget` sizes them: at the redraw rate, at least 1 Hz.
        let len = |seconds: f32, hz: u8| history_len(seconds, f32::from(hz.max(1)));
        assert_eq!(len(5.0, 20), 100);
        assert_eq!(len(0.0, 20), 2);
        assert_eq!(len(0.01, 0), 2);
        assert_eq!(len(10_000.0, 20), 1800);
        assert_eq!(len(f32::NAN, 20), 2);
        // As `set_cursor` samples them: the last value is at the cursor, the
        // others step back at `hz`, and nothing is before the start of the
        // recording.
        let time = |t: f64, start: f64, i: usize, n: usize, hz: u8| {
            history_time(t, i, n, f64::from(hz.max(1))).max(start)
        };
        assert_eq!(time(10.0, 0.0, 99, 100, 20), 10.0);
        assert_eq!(time(10.0, 0.0, 98, 100, 20), 9.95);
        assert_eq!(time(10.0, 0.0, 0, 100, 20), 10.0 - 99.0 / 20.0);
        assert_eq!(time(1.0, 0.5, 0, 100, 20), 0.5);
    }
    fn graph(source: Source, seconds: f32) -> Element {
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

    /// A recording of 101 frames at 10 Hz: speed = 10 * t, gas = t.
    fn recording(w: &Widget) -> RecordingValues {
        let frame_t: Vec<f64> = (0..=100).map(|i| f64::from(i) / 10.0).collect();
        let speed: Vec<f32> = frame_t.iter().map(|&t| 10.0 * t as f32).collect();
        let gas: Vec<f32> = frame_t.iter().map(|&t| t as f32).collect();
        let mut v = RecordingValues::new(frame_t);
        assert!(v.insert_column("speed_kmh".into(), speed));
        assert!(v.insert_column("gas".into(), gas));
        let channels = [channel("speed_kmh"), channel("gas"), channel("brake")];
        v.set_widget(w, &|s| resolve_leaf(s, &channels));
        v
    }

    fn widget(computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
        Widget {
            redraw_hz: 10,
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

    #[test]
    fn values_follow_the_cursor() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = recording(&w);
        v.set_cursor(3.04);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(30.0));
        assert_eq!(
            v.get(&com(CommonChannel::Throttle)),
            None,
            "not in the widget"
        );
        // Outside the recording the cursor is clamped.
        v.set_cursor(1e9);
        assert_eq!(v.cursor(), 10.0);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(100.0));
        v.set_cursor(-5.0);
        assert_eq!(v.cursor(), 0.0);
        assert_eq!(v.get(&com(CommonChannel::Speed)), Some(0.0));
        // Sources without data.
        assert_eq!(v.get(&Source::Timing(TimingValue::Delta)), None);
        assert_eq!(v.get(&game_channel("lmu", "x")), None);
    }

    #[test]
    fn histories_sample_the_window_before_the_cursor() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = recording(&w);
        let s = com(CommonChannel::Speed);
        v.set_cursor(5.0);
        // 1 s at 10 Hz: ten values, oldest first, the last at the cursor.
        let h = v.history(&s);
        assert_eq!(h.len(), 10);
        let expect: Vec<f32> = (0..10).map(|i| 41.0 + 1.0 * i as f32 * 1.0).collect();
        for (a, b) in h.iter().zip(&expect) {
            assert!((a - b).abs() < 1e-3, "{h:?}");
        }
        assert_eq!(h.last().copied(), v.get(&s));
        // Near the start the window is clamped to the first frame.
        v.set_cursor(0.3);
        let h = v.history(&s);
        assert_eq!(h.len(), 10);
        assert_eq!(&h[..7], &[0.0; 7]);
        assert_eq!(h[9], 3.0);
        assert!(h.windows(2).all(|p| p[0] <= p[1]), "{h:?}");
        // A source without a graph has no history.
        assert!(v.history(&com(CommonChannel::Throttle)).is_empty());
    }

    #[test]
    fn histories_keep_their_buffers_when_the_cursor_moves() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 2.0)]);
        let mut v = recording(&w);
        let s = com(CommonChannel::Speed);
        v.set_cursor(2.0);
        let (ptr, len) = (v.history(&s).as_ptr(), v.history(&s).len());
        v.set_cursor(6.0);
        assert_eq!(v.history(&s).as_ptr(), ptr);
        assert_eq!(v.history(&s).len(), len);
    }

    /// A widget with leaf and computed graphs of different lengths.
    fn busy_widget() -> Widget {
        widget(
            &[("kms", "speed / 3.6"), ("net", "kms - gas")],
            vec![
                graph(com(CommonChannel::Speed), 1.5),
                graph(Source::Computed("net".into()), 0.8),
                graph(Source::Computed("kms".into()), 2.0),
                graph(Source::Computed("nope".into()), 1.0),
                graph(Source::Timing(TimingValue::Delta), 1.0),
            ],
        )
    }

    /// Asserts that `a` and `b` give the same values and histories.
    fn assert_same(a: &RecordingValues, b: &RecordingValues, sources: &[Source]) {
        assert_eq!(a.cursor(), b.cursor());
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        for s in sources {
            assert_eq!(a.get(s), b.get(s), "{s:?} at {}", a.cursor());
            assert_eq!(
                bits(a.history(s)),
                bits(b.history(s)),
                "{s:?} at {}",
                a.cursor()
            );
        }
    }

    #[test]
    fn moving_on_equals_a_full_rebuild() {
        let w = busy_widget();
        let sources = [
            com(CommonChannel::Speed),
            Source::Computed("net".into()),
            Source::Computed("kms".into()),
            Source::Computed("nope".into()),
            Source::Timing(TimingValue::Delta),
        ];
        // Frames are at 10 Hz and the widget redraws at 10 Hz, so a whole
        // step is 0.1 s. The cursors are off the frames, so that no history
        // time is between two frames.
        let mut moves = vec![2.03, 2.13, 2.23, 2.33, 2.43, 2.63, 2.93];
        // More steps than a history holds, a jump, a seek back.
        moves.extend([2.93 + 25.0 * 0.1, 7.77, 4.02, 4.02]);
        // A part of a step, steps again, near the start and the end.
        moves.extend([4.07, 4.17, 4.27]);
        moves.extend((0..8).map(|i| 0.03 + f64::from(i) * 0.1));
        moves.extend((0..8).map(|i| 9.53 + f64::from(i) * 0.1));
        moves.extend([-5.0, 1e9]);
        let mut v = recording(&w);
        for &t in &moves {
            v.set_cursor(t);
            let mut fresh = recording(&w);
            fresh.set_cursor(t);
            assert_same(&v, &fresh, &sources);
        }
    }

    #[test]
    fn whole_steps_keep_the_older_values() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 2.0)]);
        let s = com(CommonChannel::Speed);
        let mut v = recording(&w);
        v.set_cursor(5.03);
        // Mark an old value: a move of two steps shifts it by two places.
        v.histories[0].values[10] = 12345.0;
        v.set_cursor(5.23);
        assert_eq!(v.history(&s)[8], 12345.0);
        // Any other move, or new data, makes everything again.
        v.set_cursor(5.28);
        assert!(!v.history(&s).contains(&12345.0));
        v.set_cursor(5.38);
        v.histories[0].values[10] = 12345.0;
        assert!(v.insert_column("brake".into(), vec![0.5; 101]));
        v.set_cursor(5.48);
        assert!(!v.history(&s).contains(&12345.0));
    }

    #[test]
    fn leaves_resolve_to_columns_once() {
        let w = widget(
            &[("net", "speed - brake")],
            vec![graph(Source::Computed("net".into()), 1.0)],
        );
        let mut v = recording(&w);
        // `brake` is in the channel list, not decoded; it keeps its place
        // when decoded later and when the widget changes.
        assert_eq!(v.missing(), ["brake"]);
        let n = v.columns.len();
        assert!(v.insert_column("brake".into(), vec![1.0; 101]));
        assert_eq!(v.columns.len(), n);
        assert!(v.missing().is_empty());
        let channels = [channel("speed_kmh"), channel("gas"), channel("brake")];
        v.set_widget(&w, &|s| resolve_leaf(s, &channels));
        assert_eq!(v.columns.len(), n);
        assert!(v.missing().is_empty());
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), Some(19.0));
    }

    #[test]
    fn computed_channels_are_evaluated_over_recorded_values() {
        let w = widget(
            &[
                ("kms", "speed / 3.6"),
                ("twice", "kms * 2"),
                ("bad", "nope"),
            ],
            vec![
                graph(Source::Computed("kms".into()), 1.0),
                graph(Source::Computed("twice".into()), 1.0),
            ],
        );
        let mut v = recording(&w);
        v.set_cursor(3.6);
        let kms = v.get(&Source::Computed("kms".into())).expect("kms");
        assert!((kms - 10.0).abs() < 1e-4, "{kms}");
        let twice = v.get(&Source::Computed("twice".into())).expect("twice");
        assert!((twice - 20.0).abs() < 1e-4, "{twice}");
        assert_eq!(v.get(&Source::Computed("bad".into())), None);
        // Histories of computed channels use the values of the past frames.
        let h = v.history(&Source::Computed("kms".into()));
        assert_eq!(h.len(), 10);
        assert!((h[9] - 10.0).abs() < 1e-4);
        assert!((h[0] - 10.0 * (2.7 / 3.6)).abs() < 1e-3, "{h:?}");
        assert!(h.windows(2).all(|p| p[0] <= p[1]), "{h:?}");
    }

    #[test]
    fn a_computed_channel_without_data_has_no_value() {
        // `brake` is in the channel list but has not been decoded.
        let w = widget(
            &[("net", "throttle - brake")],
            vec![graph(Source::Computed("net".into()), 1.0)],
        );
        let mut v = recording(&w);
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), None);
        assert_eq!(v.missing(), ["brake"]);
        // Decoding it makes the value appear.
        assert!(v.insert_column("brake".into(), vec![0.5; 101]));
        v.set_cursor(2.0);
        assert_eq!(v.get(&Source::Computed("net".into())), Some(1.5));
        assert!(v.missing().is_empty());
    }

    #[test]
    fn missing_and_unresolved_sources_are_listed() {
        let w = widget(
            &[("a", "speed + fuel")],
            vec![
                graph(Source::Computed("a".into()), 1.0),
                graph(Source::Timing(TimingValue::Delta), 1.0),
            ],
        );
        let v = recording(&w);
        // speed and gas are decoded; fuel has no channel; delta is timing.
        assert!(v.missing().is_empty());
        let un: Vec<&Source> = v.unresolved();
        assert_eq!(un.len(), 2);
        assert!(un.contains(&&com(CommonChannel::Fuel)));
        assert!(un.contains(&&Source::Timing(TimingValue::Delta)));
        assert_eq!(v.leaf_count(), 3);
    }

    #[test]
    fn a_column_of_the_wrong_length_is_rejected() {
        let mut v = RecordingValues::new(vec![0.0, 1.0]);
        assert!(!v.insert_column("x".into(), vec![1.0]));
        assert!(v.insert_column("x".into(), vec![1.0, 2.0]));
    }

    #[test]
    fn an_empty_recording_has_no_values() {
        let w = widget(&[], vec![graph(com(CommonChannel::Speed), 1.0)]);
        let mut v = RecordingValues::new(Vec::new());
        v.set_widget(&w, &|_| None);
        v.set_cursor(1.0);
        assert_eq!(v.span(), (0.0, 0.0));
        assert_eq!(v.get(&com(CommonChannel::Speed)), None);
        assert!(
            v.history(&com(CommonChannel::Speed))
                .iter()
                .all(|x| x.is_nan())
        );
    }
}
