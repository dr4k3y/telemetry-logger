//! Live time delta against the fastest known run.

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

/// Where the reference comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefSource {
    /// The best run of the current session.
    Session,
    /// The chosen recording.
    File,
    /// The fastest recording of the stage in the recordings folder.
    Folder,
}

impl RefSource {
    pub fn label(self) -> &'static str {
        match self {
            RefSource::Session => "session",
            RefSource::File => "file",
            RefSource::Folder => "folder",
        }
    }
}

/// A reference from a recording, valid for one stage.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRef {
    /// Stage key ([`tl_analysis::stage_key_of`]) of the recording.
    pub stage: String,
    pub lap: RefLap,
    pub source: RefSource,
}

/// What the overlay shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeltaView {
    /// Time lost (+) or gained (-) against the reference at the current spot.
    pub delta: Option<f64>,
    /// Reference time plus the current delta.
    pub predicted: Option<f64>,
    /// Time of the reference and where it comes from.
    pub reference: Option<(f64, RefSource)>,
    /// Result of the last completed run against the reference it was driven
    /// against (shown until the next run is under way).
    pub final_delta: Option<f64>,
    /// The last completed run became the new reference.
    pub new_best: bool,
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
    view: DeltaView,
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
        self.view = DeltaView::default();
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
        self.view.reference = self.reference().map(|(l, s)| (l.total(), s));
    }

    /// Forget what is shown (not the references): called when the overlay
    /// appears again after a menu, pause or restart, so nothing of the
    /// previous run is shown until the current one moves.
    pub fn clear_view(&mut self) {
        self.view = DeltaView {
            reference: self.view.reference,
            ..DeltaView::default()
        };
        self.just_completed = false;
    }

    /// The current run moved on.
    pub fn update(&mut self, p: &RunProgress) -> &DeltaView {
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
    pub fn complete(&mut self, c: &Completed) -> &DeltaView {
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

    pub fn view(&self) -> &DeltaView {
        &self.view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive run `id` over `length` m at `speed` m/s, polled at 30 Hz.
    fn drive(t: &mut DeltaTracker, id: u64, speed: f64, length: f64) -> Vec<DeltaView> {
        let mut views = Vec::new();
        let mut time = 0.0;
        loop {
            let dist = (speed * time).min(length);
            views.push(*t.update(&RunProgress {
                id,
                time: Some(time),
                dist,
            }));
            if dist >= length {
                break;
            }
            time += 1.0 / 30.0;
        }
        views.push(*t.complete(&Completed {
            id,
            time: length / speed,
        }));
        views
    }

    fn saved(stage: &str, speed: f64, length: f64, source: RefSource) -> SavedRef {
        let lap = RefLap::from_samples(
            (0..=length as u32).map(|d| (f64::from(d), f64::from(d) / speed)),
            length / speed,
        )
        .unwrap();
        SavedRef {
            stage: stage.into(),
            lap,
            source,
        }
    }

    #[test]
    fn first_run_becomes_the_reference_and_is_beaten() {
        let mut t = DeltaTracker::new();
        t.session(1, Some("acr: A".into()));
        let first = drive(&mut t, 1, 10.0, 1000.0);
        assert!(first[..first.len() - 1].iter().all(|v| v.delta.is_none()));
        let done = first.last().unwrap();
        assert!(done.new_best && done.final_delta.is_none());
        assert_eq!(done.reference, Some((100.0, RefSource::Session)));

        // Slower: loses 0.025 s per metre, the reference stays.
        let second = drive(&mut t, 2, 8.0, 1000.0);
        let mid = second[second.len() / 2];
        let expected = mid.delta.unwrap();
        assert!(expected > 0.0);
        assert!((mid.predicted.unwrap() - (100.0 + expected)).abs() < 1e-9);
        let done = second.last().unwrap();
        assert!((done.final_delta.unwrap() - 25.0).abs() < 1e-9);
        assert!(!done.new_best);
        assert_eq!(done.reference, Some((100.0, RefSource::Session)));

        // Faster: becomes the reference.
        let third = drive(&mut t, 3, 12.5, 1000.0);
        assert!(third[third.len() / 2].delta.unwrap() < 0.0);
        let done = third.last().unwrap();
        assert!((done.final_delta.unwrap() + 20.0).abs() < 1e-9);
        assert!(done.new_best);
        assert_eq!(done.reference, Some((80.0, RefSource::Session)));
    }

    #[test]
    fn saved_reference_applies_to_its_stage_and_can_be_beaten() {
        let mut t = DeltaTracker::new();
        t.set_saved(Some(saved("acr: A", 10.0, 1000.0, RefSource::File)));
        t.session(1, Some("acr: B".into()));
        assert!(t.reference().is_none(), "other stage");
        t.session(2, Some("acr: A".into()));
        assert_eq!(t.view().reference, Some((100.0, RefSource::File)));

        // Slower than the file: the file stays the reference.
        let v = drive(&mut t, 1, 9.0, 1000.0);
        assert!(v[v.len() / 2].delta.unwrap() > 0.0);
        assert_eq!(t.view().reference, Some((100.0, RefSource::File)));
        // Faster than the file: the session's run takes over.
        let v = drive(&mut t, 2, 11.0, 1000.0);
        assert!(v.last().unwrap().new_best);
        assert_eq!(t.reference().unwrap().1, RefSource::Session);
        // A faster saved reference wins again.
        t.set_saved(Some(saved("acr: A", 20.0, 1000.0, RefSource::Folder)));
        assert_eq!(t.view().reference, Some((50.0, RefSource::Folder)));
    }

    #[test]
    fn a_new_session_forgets_the_best_run() {
        let mut t = DeltaTracker::new();
        t.session(1, Some("lmu: Spa".into()));
        drive(&mut t, 1, 10.0, 500.0);
        assert!(t.reference().is_some());
        t.session(1, Some("lmu: Spa".into()));
        assert!(t.reference().is_some(), "same session");
        t.session(2, Some("lmu: Spa".into()));
        assert!(t.reference().is_none());
    }

    #[test]
    fn a_run_traced_from_the_middle_is_no_reference() {
        let mut t = DeltaTracker::new();
        t.session(1, None);
        for i in 0..100 {
            let time = 50.0 + f64::from(i) * 0.1;
            t.update(&RunProgress {
                id: 7,
                time: Some(time),
                dist: time * 10.0,
            });
        }
        let v = *t.complete(&Completed { id: 7, time: 60.0 });
        assert!(!v.new_best);
        assert!(t.reference().is_none());
    }

    #[test]
    fn final_result_is_held_into_the_next_run() {
        let mut t = DeltaTracker::new();
        t.session(1, None);
        drive(&mut t, 1, 10.0, 100.0);
        drive(&mut t, 2, 5.0, 100.0);
        let p = |time: f64| RunProgress {
            id: 3,
            time: Some(time),
            dist: time * 10.0,
        };
        // The next lap starts right after the completed one.
        assert!(t.update(&p(1.0)).final_delta.is_some());
        assert!(t.update(&p(6.0)).final_delta.is_none());
    }

    #[test]
    fn a_restart_clears_the_result() {
        let mut t = DeltaTracker::new();
        t.session(1, None);
        drive(&mut t, 1, 10.0, 100.0);
        drive(&mut t, 2, 5.0, 100.0);
        assert!(t.view().final_delta.is_some());
        // Rolling on after the finish, then a restart with a countdown.
        t.update(&RunProgress {
            id: 2,
            time: Some(20.5),
            dist: 101.0,
        });
        let v = *t.update(&RunProgress {
            id: 3,
            time: None,
            dist: 0.0,
        });
        assert_eq!(v.final_delta, None);
        assert_eq!(v.delta, None);
        assert!(v.reference.is_some(), "the reference stays");
    }

    #[test]
    fn clearing_the_view_keeps_the_reference() {
        let mut t = DeltaTracker::new();
        t.session(1, None);
        drive(&mut t, 1, 10.0, 100.0);
        let v = drive(&mut t, 2, 8.0, 100.0);
        assert!(v.last().unwrap().final_delta.is_some());
        t.clear_view();
        let v = *t.view();
        assert_eq!((v.delta, v.final_delta, v.new_best), (None, None, false));
        assert_eq!(v.reference.map(|r| r.0), Some(10.0));
    }
}
