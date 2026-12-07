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
mod tests;
