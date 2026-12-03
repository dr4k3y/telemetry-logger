//! Splitting a recording into runs. A restart keeps writing the same file;
//! ACR resets the stage clock (`current_time`) and `distance_traveled`, which
//! is what this module detects.

use std::ops::Range;

/// One graphics sample, reduced to what run detection needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GfxSample {
    /// Seconds since the recording start.
    pub t: f64,
    /// Stage clock in seconds (`None` if it could not be parsed).
    pub clock: Option<f32>,
    pub dist: f32,
}

/// A run found in the graphics samples.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSpan {
    pub gfx: Range<usize>,
    /// Recording time at which the stage clock read 0 (`None`: never started).
    pub clock_zero: Option<f64>,
    /// `distance_traveled` when the clock started.
    pub dist0: f32,
    /// Highest stage clock seen.
    pub stage_time: f32,
    /// Distance driven after the clock started.
    pub length: f32,
}

/// Clock going back by more than this means a restart.
const CLOCK_RESET_S: f32 = 0.5;
/// Distance going back by more than this means a restart.
const DIST_RESET_M: f32 = 50.0;

/// Parse an ACR time string such as `03:20.410` or `1:02:03.500` to seconds.
pub fn parse_clock(s: &str) -> Option<f32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    s.split(':').try_fold(0f32, |acc, part| {
        Some(acc * 60.0 + part.parse::<f32>().ok()?)
    })
}

pub fn split_runs(s: &[GfxSample]) -> Vec<RunSpan> {
    let mut starts = vec![0];
    for i in 1..s.len() {
        let (a, b) = (s[i - 1], s[i]);
        let clock_reset = matches!((a.clock, b.clock), (Some(x), Some(y)) if y < x - CLOCK_RESET_S);
        if clock_reset || b.dist < a.dist - DIST_RESET_M {
            starts.push(i);
        }
    }
    if s.is_empty() {
        return Vec::new();
    }
    starts.push(s.len());
    starts.windows(2).map(|w| describe(s, w[0]..w[1])).collect()
}

fn describe(s: &[GfxSample], gfx: Range<usize>) -> RunSpan {
    let run = &s[gfx.clone()];
    let first_running = run.iter().position(|g| g.clock.is_some_and(|c| c > 0.0));
    let (clock_zero, dist0) = match first_running {
        Some(i) => {
            let g = run[i];
            let before = run[i.saturating_sub(1)];
            (Some(g.t - f64::from(g.clock.unwrap_or(0.0))), before.dist)
        }
        None => (None, run[0].dist),
    };
    let stage_time = run.iter().filter_map(|g| g.clock).fold(0f32, f32::max);
    let length = run
        .iter()
        .skip(first_running.unwrap_or(run.len()))
        .map(|g| g.dist - dist0)
        .fold(0f32, f32::max);
    RunSpan {
        gfx,
        clock_zero,
        dist0,
        stage_time,
        length,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(t: f64, clock: f32, dist: f32) -> GfxSample {
        GfxSample {
            t,
            clock: Some(clock),
            dist,
        }
    }

    #[test]
    fn parses_clock_strings() {
        assert_eq!(parse_clock("00:00.000"), Some(0.0));
        assert!((parse_clock("03:20.410").unwrap() - 200.41).abs() < 1e-3);
        assert!((parse_clock("1:02:03.5").unwrap() - 3723.5).abs() < 1e-3);
        assert_eq!(parse_clock(""), None);
        assert_eq!(parse_clock("--:--"), None);
    }

    #[test]
    fn restart_splits_runs() {
        // Countdown, drive 3 s, restart (clock and distance reset), countdown, drive.
        let s = vec![
            g(0.0, 0.0, 223.0),
            g(1.0, 0.0, 223.0),
            g(2.0, 0.5, 225.0),
            g(3.0, 1.5, 240.0),
            g(4.5, 3.0, 300.0),
            g(10.0, 0.0, 223.0),
            g(12.0, 0.0, 223.0),
            g(13.0, 0.8, 230.0),
            g(14.0, 1.8, 260.0),
        ];
        let runs = split_runs(&s);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].gfx, 0..5);
        assert_eq!(runs[0].clock_zero, Some(1.5));
        assert_eq!(runs[0].dist0, 223.0);
        assert_eq!(runs[0].stage_time, 3.0);
        assert_eq!(runs[0].length, 77.0);
        assert_eq!(runs[1].gfx, 5..9);
        assert!((runs[1].clock_zero.unwrap() - 12.2).abs() < 1e-6);
    }

    #[test]
    fn run_that_never_started() {
        let s = vec![g(0.0, 0.0, 100.0), g(1.0, 0.0, 100.0)];
        let runs = split_runs(&s);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].clock_zero, None);
        assert_eq!(runs[0].length, 0.0);
        assert!(split_runs(&[]).is_empty());
    }

    #[test]
    fn distance_reset_without_clock_splits() {
        let s = vec![
            GfxSample {
                t: 0.0,
                clock: None,
                dist: 1000.0,
            },
            GfxSample {
                t: 1.0,
                clock: None,
                dist: 10.0,
            },
        ];
        assert_eq!(split_runs(&s).len(), 2);
    }
}
