//! Live time delta against the fastest known run.

use tl_widgets::delta::{DeltaValues, RefSource};

use crate::reference::RefLap;
use crate::source::{Completed, RunProgress};

/// Trace samples closer than this along the distance are not kept.
const TRACE_STEP_M: f64 = 1.0;
/// A run becomes a reference only if the trace saw its start: the first
/// sample at most this long after the clock started...
const TRACE_START_S: f64 = 1.0;
/// ...and at most this far from the start.
const TRACE_START_M: f64 = 30.0;
/// The result of a completed run is shown this far into the next run, when
/// that run starts right away (the next lap on a circuit).
const FINAL_HOLD_S: f64 = 5.0;
/// Room for a long stage at one sample per metre (no growth while driving).
const TRACE_CAPACITY: usize = 32 * 1024;

/// A reference from a recording, valid for one stage.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRef {
    /// Stage key ([`tl_analysis::stage_key_of`]) of the recording.
    pub stage: String,
    pub lap: RefLap,
    pub source: RefSource,
}

/// Keeps the best run of the session and the saved reference, and computes
/// the delta of the current run against the faster of the two.
#[derive(Debug, Default)]
pub struct DeltaTracker {
    session_key: Option<u64>,
    stage: Option<String>,
    session_best: Option<RefLap>,
    saved: Option<SavedRef>,
    /// Run being traced and its `(distance, time)` samples.
    trace_id: Option<u64>,
    trace: Vec<(f64, f64)>,
    /// Run whose completion was handled.
    completed_id: Option<u64>,
    /// A run was completed and no update came since: a new run now follows
    /// it directly (next lap), so its result stays on screen for a while.
    just_completed: bool,
    view: DeltaValues,
}

impl DeltaTracker {
    pub fn new() -> Self {
        Self {
            trace: Vec::with_capacity(TRACE_CAPACITY),
            ..Self::default()
        }
    }

    /// The current session (`stage`: its stage key). A different session
    /// forgets the session's best run; the menu in between does not.
    pub fn session(&mut self, key: u64, stage: Option<String>) {
        if self.session_key == Some(key) {
            return;
        }
        self.session_key = Some(key);
        self.stage = stage;
        self.session_best = None;
        self.trace_id = None;
        self.trace.clear();
        self.completed_id = None;
        self.view = DeltaValues::default();
        self.refresh_reference();
    }

    /// Stage key of the current session.
    pub fn stage(&self) -> Option<&str> {
        self.stage.as_deref()
    }

    /// Reference from a recording (`None`: none chosen or found). Used only
    /// while its stage is the session's.
    pub fn set_saved(&mut self, saved: Option<SavedRef>) {
        self.saved = saved;
        self.refresh_reference();
    }

    /// The faster of the session's best run and the matching saved reference.
    pub fn reference(&self) -> Option<(&RefLap, RefSource)> {
        let saved = self
            .saved
            .as_ref()
            .filter(|s| self.stage.as_deref() == Some(s.stage.as_str()))
            .map(|s| (&s.lap, s.source));
        let session = self.session_best.as_ref().map(|l| (l, RefSource::Session));
        match (session, saved) {
            (Some(a), Some(b)) => Some(if b.0.total() < a.0.total() { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    fn refresh_reference(&mut self) {
        self.view.reference = self.reference().map(|(l, s)| (l.total(), s.label()));
    }

    /// Forget what is shown (not the references): called when the overlay
    /// appears again after a menu, pause or restart, so nothing of the
    /// previous run is shown until the current one moves.
    pub fn clear_view(&mut self) {
        self.view = DeltaValues {
            reference: self.view.reference,
            ..DeltaValues::default()
        };
        self.just_completed = false;
    }

    /// The current run moved on.
    pub fn update(&mut self, p: &RunProgress) -> &DeltaValues {
        let follows_completion = std::mem::take(&mut self.just_completed);
        if self.trace_id != Some(p.id) {
            self.trace_id = Some(p.id);
            self.trace.clear();
            self.view.delta = None;
            self.view.predicted = None;
            // A restart, or a new run long after the last finish: its result
            // is no longer of interest.
            if !follows_completion {
                self.view.final_delta = None;
                self.view.new_best = false;
            }
        }
        let Some(time) = p.time else {
            return &self.view;
        };
        if self.completed_id == Some(p.id) {
            // Past the finish line: keep showing the result.
            return &self.view;
        }
        if time > FINAL_HOLD_S {
            self.view.final_delta = None;
            self.view.new_best = false;
        }
        if self
            .trace
            .last()
            .is_none_or(|&(d, _)| p.dist >= d + TRACE_STEP_M)
        {
            self.trace.push((p.dist, time));
        }
        let delta = self
            .reference()
            .and_then(|(r, _)| Some((time - r.time_at(p.dist)?, r.total())));
        self.view.delta = delta.map(|(d, _)| d);
        self.view.predicted = delta.map(|(d, total)| total + d);
        &self.view
    }

    /// A run was completed: show its result and keep it if it is the
    /// session's best.
    pub fn complete(&mut self, c: &Completed) -> &DeltaValues {
        if self.completed_id == Some(c.id) {
            return &self.view;
        }
        self.completed_id = Some(c.id);
        self.just_completed = true;
        let before = self.reference().map(|(r, _)| r.total());
        self.view.final_delta = before.map(|total| c.time - total);
        self.view.delta = self.view.final_delta;
        self.view.predicted = None;
        self.view.new_best = before.is_none_or(|total| c.time < total);

        let saw_start = self
            .trace
            .first()
            .is_some_and(|&(d, t)| t <= TRACE_START_S && d <= TRACE_START_M);
        let faster = self
            .session_best
            .as_ref()
            .is_none_or(|b| c.time < b.total());
        if self.trace_id == Some(c.id)
            && saw_start
            && faster
            && let Some(lap) = RefLap::from_samples(self.trace.iter().copied(), c.time)
        {
            self.session_best = Some(lap);
        }
        if !saw_start || self.trace_id != Some(c.id) {
            self.view.new_best = false;
        }
        self.refresh_reference();
        &self.view
    }

    pub fn view(&self) -> &DeltaValues {
        &self.view
    }
}

#[cfg(test)]
mod tests;
