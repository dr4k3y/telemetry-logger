//! Reference runs: time along the distance of a completed run.

use tl_analysis::series::time_at_distance;
use tl_analysis::{Recording, Run, fastest_finished};

/// Samples closer than this along the distance are not kept.
const MIN_STEP_M: f64 = 0.5;
/// A gap between recorded frames longer than this is a pause (frames are only
/// recorded while driving) and is removed from the run's time.
const MAX_FRAME_GAP_S: f64 = 0.5;

/// Time along the distance of a completed run.
#[derive(Debug, Clone, PartialEq)]
pub struct RefLap {
    dist: Vec<f64>,
    time: Vec<f64>,
    total: f64,
}

impl RefLap {
    /// Reference from `(distance, time)` samples sorted by distance, with
    /// the official run time `total`. `None` without at least two samples.
    pub fn from_samples(samples: impl IntoIterator<Item = (f64, f64)>, total: f64) -> Option<Self> {
        let mut dist: Vec<f64> = Vec::new();
        let mut time: Vec<f64> = Vec::new();
        for (d, t) in samples {
            if !d.is_finite() || !t.is_finite() {
                continue;
            }
            match dist.last() {
                Some(&last) if d < last + MIN_STEP_M => {}
                _ => {
                    dist.push(d);
                    time.push(t);
                }
            }
        }
        (dist.len() >= 2 && total > 0.0).then_some(Self { dist, time, total })
    }

    /// Reference from a recorded run that reached the finish. Pauses (gaps
    /// without frames) are removed from the time axis, so it matches the
    /// run's clock.
    pub fn from_run(run: &Run) -> Option<Self> {
        if !run.finished || run.stage_time <= 0.0 {
            return None;
        }
        let (xt, xd) = (&run.x_time, &run.x_dist);
        let mut removed = 0.0;
        let mut usual_dt = 0.01;
        let samples = (0..xt.len().min(xd.len())).map(|i| {
            if i > 0 {
                let dt = xt[i] - xt[i - 1];
                // Only gaps after the start: the clock does not run before it.
                if dt > MAX_FRAME_GAP_S && xt[i - 1] > 0.0 {
                    removed += dt - usual_dt;
                } else if dt > 0.0 {
                    usual_dt = dt;
                }
            }
            (xd[i], xt[i] - removed)
        });
        Self::from_samples(samples, f64::from(run.stage_time))
    }

    /// Official run time (s).
    pub fn total(&self) -> f64 {
        self.total
    }

    /// Distance covered by the samples (m).
    pub fn length(&self) -> f64 {
        self.dist.last().copied().unwrap_or(0.0)
    }

    /// Run time at which the reference reached distance `d`.
    pub fn time_at(&self, d: f64) -> Option<f64> {
        time_at_distance(&self.dist, &self.time, d)
    }
}

/// The fastest run of `rec` that reached the finish line (or completed lap).
/// Runs without a stage time are left out first: a run that never started
/// its clock cannot be a reference.
pub fn best_finished_run(rec: &Recording) -> Option<&Run> {
    fastest_finished(rec.runs.iter().filter(|r| r.stage_time > 0.0), |r| *r)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn run(x_time: Vec<f64>, x_dist: Vec<f64>, stage_time: f32, finished: bool) -> Run {
        Run {
            index: 0,
            start: 0.0,
            clock_zero: Some(0.0),
            dist0: 0.0,
            stage_time,
            length: x_dist.last().copied().unwrap_or(0.0) as f32,
            finished,
            frames: 0..x_time.len(),
            pos: 0..0,
            x_time: Arc::from(x_time),
            x_dist: Arc::from(x_dist),
        }
    }

    #[test]
    fn samples_are_thinned_and_interpolated() {
        let r = RefLap::from_samples((0..=100).map(|i| (f64::from(i) * 0.1, f64::from(i))), 100.0)
            .unwrap();
        // 0.1 m steps thinned to >= 0.5 m.
        assert!(r.dist.len() <= 21);
        assert_eq!(r.time_at(5.0), Some(50.0));
        assert_eq!(r.length(), 10.0);
        assert!(RefLap::from_samples([(0.0, 0.0)], 1.0).is_none());
        assert!(RefLap::from_samples([(0.0, 0.0), (1.0, 1.0)], 0.0).is_none());
    }

    #[test]
    fn pauses_are_removed_from_recorded_runs() {
        // 10 m/s at 100 Hz; a 30 s pause after 5 s.
        let mut t = Vec::new();
        let mut d = Vec::new();
        for i in 0..=1000 {
            let clock = f64::from(i) * 0.01;
            t.push(if clock > 5.0 { clock + 30.0 } else { clock });
            d.push(clock * 10.0);
        }
        let r = RefLap::from_run(&run(t, d, 10.0, true)).unwrap();
        let at = r.time_at(80.0).unwrap();
        assert!((at - 8.0).abs() < 0.02, "{at}");
        assert_eq!(r.total(), 10.0);
        // Unfinished runs are no reference.
        assert!(RefLap::from_run(&run(vec![0.0, 1.0], vec![0.0, 10.0], 1.0, false)).is_none());
    }
}
