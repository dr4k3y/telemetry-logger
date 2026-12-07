//! Splitting a recording into runs. A restart keeps writing the same file;
//! ACR resets the stage clock (`current_time`) and `distance_traveled`, which
//! is what this module detects.

use std::ops::Range;

use tl_analysis::series::split_at;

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
    /// Distance driven after the clock started (up to the finish line if finished).
    pub length: f32,
    /// The stage was driven to the finish: the clock stopped while the game
    /// kept publishing frames.
    pub finished: bool,
}

/// Clock going back by more than this means a restart.
const CLOCK_RESET_S: f32 = 0.5;
/// Distance going back by more than this means a restart.
const DIST_RESET_M: f32 = 50.0;
/// The clock standing still this long while graphics frames keep coming means
/// the finish line was crossed. A pause stops the frames, a restart or exit
/// happens with the clock still running, so neither looks like a finish.
const FINISH_HOLD_S: f64 = 2.0;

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

/// Parse a NUL-terminated UTF-16 time string (the `current_time` field)
/// without allocating; see [`parse_clock`].
pub fn parse_clock_units(units: impl IntoIterator<Item = u16>) -> Option<f32> {
    let mut buf = [0u8; 32];
    let mut len = 0;
    for u in units.into_iter().take_while(|&u| u != 0) {
        let b = u8::try_from(u).ok().filter(u8::is_ascii)?;
        *buf.get_mut(len)? = b;
        len += 1;
    }
    parse_clock(std::str::from_utf8(&buf[..len]).ok()?)
}

/// Whether sample `b` starts a new run after sample `a` (restart: the stage
/// clock or the distance went back).
fn is_restart(a: &GfxSample, b: &GfxSample) -> bool {
    let clock_reset = matches!((a.clock, b.clock), (Some(x), Some(y)) if y < x - CLOCK_RESET_S);
    clock_reset || b.dist < a.dist - DIST_RESET_M
}

pub fn split_runs(s: &[GfxSample]) -> Vec<RunSpan> {
    split_at(s.len(), |i| is_restart(&s[i - 1], &s[i]))
        .into_iter()
        .map(|gfx| describe(s, gfx))
        .collect()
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
    // First sample showing the final clock value, and whether frames kept
    // coming with the clock stopped there.
    let stopped = run.iter().position(|g| g.clock == Some(stage_time));
    let finished = stage_time > 0.0
        && stopped.is_some_and(|i| {
            run[i..]
                .iter()
                .take_while(|g| g.clock == Some(stage_time))
                .last()
                .is_some_and(|last| last.t - run[i].t >= FINISH_HOLD_S)
        });
    let length = match (finished, stopped) {
        (true, Some(i)) => run[i].dist - dist0,
        _ => run
            .iter()
            .skip(first_running.unwrap_or(run.len()))
            .map(|g| g.dist - dist0)
            .fold(0f32, f32::max),
    };
    RunSpan {
        gfx,
        clock_zero,
        dist0,
        stage_time,
        length,
        finished,
    }
}

/// Where the current run is, after one more graphics sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunStep {
    /// Changes on every restart.
    pub id: u64,
    /// Stage clock (s), `None` before it started.
    pub time: Option<f64>,
    /// Distance driven since the clock started (m, never decreasing): the
    /// same axis as the decoder's `x_dist`.
    pub dist: f64,
    /// Stage time, reported once when the run is seen to have finished.
    pub finished: Option<f64>,
}

/// [`split_runs`] one sample at a time, for live timing: the same restarts,
/// start distance and finish detection.
#[derive(Debug, Default)]
pub struct RunTracker {
    id: u64,
    /// Previous sample of the current run.
    prev: Option<GfxSample>,
    /// Distance when the clock started.
    dist0: Option<f32>,
    max_dist: f64,
    /// Clock value standing still and the time it was first seen.
    hold: Option<(f32, f64)>,
    finished: bool,
}

impl RunTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a new graphics sample (only when the game published one).
    pub fn push(&mut self, s: GfxSample) -> RunStep {
        if self.prev.is_some_and(|a| is_restart(&a, &s)) {
            *self = Self {
                id: self.id + 1,
                ..Self::default()
            };
        }
        let running = s.clock.is_some_and(|c| c > 0.0);
        if self.dist0.is_none() && running {
            self.dist0 = Some(self.prev.map_or(s.dist, |p| p.dist));
        }
        let mut finished = None;
        if let (Some(c), true) = (s.clock, running) {
            match self.hold {
                Some((held, since)) if held == c => {
                    if !self.finished && s.t - since >= FINISH_HOLD_S {
                        self.finished = true;
                        finished = Some(f64::from(c));
                    }
                }
                _ => self.hold = Some((c, s.t)),
            }
        }
        if let Some(d0) = self.dist0 {
            self.max_dist = self.max_dist.max(f64::from(s.dist - d0));
        }
        self.prev = Some(s);
        RunStep {
            id: self.id,
            time: self.dist0.and(s.clock).map(f64::from),
            dist: self.max_dist,
            finished,
        }
    }
}

#[cfg(test)]
mod tests;
