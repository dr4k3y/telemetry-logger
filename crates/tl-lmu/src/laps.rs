//! Splitting an LMU recording into laps.
//!
//! The telemetry record carries the lap number and the session time the lap
//! started (`mLapStartET`), so laps and lap times come straight from the game.
//! Distance comes from the scoring record's `mLapDist` (position along the
//! track, ~5 Hz), unwrapped across the finish line and interpolated to every
//! telemetry frame; unlike integrated speed it is the same on every lap, so
//! laps line up when compared by distance.

use std::ops::Range;

use tl_analysis::series::interpolate;

/// What lap splitting needs from one telemetry frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TelemSample {
    /// Seconds since the recording start.
    pub t: f64,
    /// Game session time (`mElapsedTime`).
    pub et: f64,
    pub lap: i32,
    pub lap_start_et: f64,
}

/// What lap splitting needs from one scoring frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoringSample {
    /// Seconds since the recording start.
    pub t: f64,
    /// Player's distance along the track (m).
    pub lap_dist: f64,
    /// Track length (m).
    pub track_length: f64,
}

/// One lap found in the telemetry frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Lap {
    pub frames: Range<usize>,
    pub lap: i32,
    pub lap_start_et: f64,
    /// Recording time at which the lap started.
    pub clock_zero: f64,
    /// Lap time if complete, else the time driven in the lap (s).
    pub time: f64,
    /// Driven from the line to the line.
    pub complete: bool,
    /// Distance along the lap at every frame (m, never decreasing).
    pub x_dist: Vec<f64>,
    /// Time since the lap started at every frame (s).
    pub x_time: Vec<f64>,
}

/// Session time going back by more than this means a new session or restart.
const ET_RESET_S: f64 = 0.5;
/// Gap in scoring samples over which distance is not interpolated.
const MAX_INTERP_GAP_S: f64 = 1.0;
/// A complete lap starts within this fraction of the track after the line
/// and ends within it before the line (out laps from the pits do not).
const LINE_TOLERANCE: f64 = 0.05;
/// Lap start times of consecutive laps may differ by this much from the
/// previous lap's end (float noise).
const LAP_JOIN_S: f64 = 0.05;
/// A complete lap must be recorded from its start: the first frame may come
/// at most this long after the lap started. The first lap of a session starts
/// when the session does (`mLapStartET` 0), while the car still sits in the
/// garage, so an out lap from a pit box just past the line is not complete.
const START_COVERED_S: f64 = 0.5;

/// Distance along the track unwrapped across the finish line (adds the
/// track length whenever the distance drops by more than half a lap).
fn unwrapped_distance(scoring: &[ScoringSample]) -> Vec<f64> {
    let mut out = Vec::with_capacity(scoring.len());
    let mut offset = 0.0;
    let mut prev: Option<f64> = None;
    for s in scoring {
        if let Some(p) = prev
            && s.track_length > 0.0
        {
            if s.lap_dist < p - s.track_length / 2.0 {
                offset += s.track_length;
            } else if s.lap_dist > p + s.track_length / 2.0 {
                offset -= s.track_length; // backwards across the line
            }
        }
        prev = Some(s.lap_dist);
        out.push(s.lap_dist + offset);
    }
    out
}

/// Split telemetry into laps and compute their distance and time axes.
pub fn split_laps(telem: &[TelemSample], scoring: &[ScoringSample]) -> Vec<Lap> {
    if telem.is_empty() {
        return Vec::new();
    }
    let track_length = scoring
        .iter()
        .rev()
        .map(|s| s.track_length)
        .find(|&l| l > 0.0)
        .unwrap_or(0.0);
    let frame_t: Vec<f64> = telem.iter().map(|s| s.t).collect();
    let dist: Vec<f64> = if scoring.is_empty() {
        vec![f64::NAN; telem.len()]
    } else {
        let st: Vec<f64> = scoring.iter().map(|s| s.t).collect();
        let d: Vec<f32> = unwrapped_distance(scoring)
            .iter()
            .map(|&v| v as f32)
            .collect();
        interpolate(&st, &d, &frame_t, MAX_INTERP_GAP_S)
            .into_iter()
            .map(f64::from)
            .collect()
    };

    let mut starts = vec![0];
    for i in 1..telem.len() {
        let (a, b) = (telem[i - 1], telem[i]);
        if b.lap != a.lap || b.lap_start_et != a.lap_start_et || b.et < a.et - ET_RESET_S {
            starts.push(i);
        }
    }
    starts.push(telem.len());

    let mut laps: Vec<Lap> = starts
        .windows(2)
        // When leaving the track the game moves the car to the garage and
        // starts a new lap that "starts" after the frame's own time: no lap.
        .filter(|w| telem[w[1] - 1].et > telem[w[0]].lap_start_et)
        .map(|w| {
            let frames = w[0]..w[1];
            let first = telem[frames.start];
            let last = telem[frames.end - 1];
            let x_time: Vec<f64> = telem[frames.clone()]
                .iter()
                .map(|s| s.et - first.lap_start_et)
                .collect();
            // Distance from the line: subtract the whole laps before the start.
            let d0 = dist[frames.start];
            let base = if track_length > 0.0 && d0.is_finite() {
                // Whole laps before the start. A lap that starts at the line
                // may begin a little before it (scoring is only ~5 Hz); an
                // out lap starts anywhere and keeps its distance from the line.
                let laps = d0 / track_length;
                if laps.fract() > 1.0 - LINE_TOLERANCE {
                    laps.ceil() * track_length
                } else {
                    laps.floor() * track_length
                }
            } else {
                d0
            };
            let mut max = 0.0f64;
            let x_dist: Vec<f64> = dist[frames.clone()]
                .iter()
                .map(|&d| {
                    if d.is_finite() {
                        max = max.max(d - base);
                    }
                    max
                })
                .collect();
            Lap {
                frames,
                lap: first.lap,
                lap_start_et: first.lap_start_et,
                clock_zero: first.t - (first.et - first.lap_start_et),
                time: last.et - first.lap_start_et,
                complete: false,
                x_dist,
                x_time,
            }
        })
        .collect();

    // A lap is complete when the next lap follows it directly, it started at
    // the line and reached the line again.
    for i in 0..laps.len().saturating_sub(1) {
        let next_start = laps[i + 1].lap_start_et;
        let lap = &laps[i];
        let follows =
            lap.lap.checked_add(1) == Some(laps[i + 1].lap) && next_start > lap.lap_start_et;
        let ended = telem[lap.frames.end - 1].et <= next_start + LAP_JOIN_S;
        let started = telem[lap.frames.start].et - lap.lap_start_et <= START_COVERED_S;
        let from_line = track_length <= 0.0
            || (lap
                .x_dist
                .first()
                .is_some_and(|&d| d < LINE_TOLERANCE * track_length)
                && lap
                    .x_dist
                    .last()
                    .is_some_and(|&d| d > (1.0 - LINE_TOLERANCE) * track_length));
        if follows && ended && started && from_line {
            let time = next_start - lap.lap_start_et;
            laps[i].complete = true;
            laps[i].time = time;
        }
    }
    laps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three laps of a 1000 m track at 50 m/s (20 s each), telemetry at
    /// 10 Hz, scoring at 2 Hz; the first lap starts from the pits at 400 m.
    fn session() -> (Vec<TelemSample>, Vec<ScoringSample>) {
        let mut telem = Vec::new();
        let mut scoring = Vec::new();
        let start_dist = 400.0;
        for i in 0..=500 {
            let t = f64::from(i) * 0.1;
            let et = 100.0 + t;
            let driven = start_dist + 50.0 * t;
            let lap = (driven / 1000.0).floor() as i32;
            let lap_start_et = if lap == 0 {
                100.0
            } else {
                100.0 + (f64::from(lap) * 1000.0 - start_dist) / 50.0
            };
            telem.push(TelemSample {
                t,
                et,
                lap,
                lap_start_et,
            });
            if i % 5 == 0 {
                scoring.push(ScoringSample {
                    t,
                    lap_dist: driven % 1000.0,
                    track_length: 1000.0,
                });
            }
        }
        (telem, scoring)
    }

    #[test]
    fn splits_laps_and_finds_complete_ones() {
        let (telem, scoring) = session();
        let laps = split_laps(&telem, &scoring);
        assert_eq!(laps.len(), 3);
        // Out lap from the pits: not complete, distance from the line.
        assert_eq!(laps[0].lap, 0);
        assert!(!laps[0].complete);
        assert!((laps[0].x_dist[0] - 400.0).abs() < 1.0);
        // Full lap: line to line, 20 s.
        assert_eq!(laps[1].lap, 1);
        assert!(laps[1].complete);
        assert!((laps[1].time - 20.0).abs() < 1e-9);
        assert!(laps[1].x_dist[0] < 10.0);
        assert!(*laps[1].x_dist.last().unwrap() > 990.0);
        assert!(laps[1].x_dist.windows(2).all(|w| w[0] <= w[1]));
        assert!((laps[1].x_time[0]).abs() < 0.11);
        assert!((laps[1].clock_zero - 12.0).abs() < 1e-9);
        // Last lap: the recording ends during it.
        assert!(!laps[2].complete);
    }

    #[test]
    fn out_lap_from_a_box_past_the_line_is_not_complete() {
        // The session (and lap 0) starts at ET 0, the car leaves the box at
        // 10 m past the line at ET 10 and does a whole lap to the line.
        let mut telem = Vec::new();
        let mut scoring = Vec::new();
        for i in 0..=300 {
            let t = f64::from(i) * 0.1;
            let driven = 10.0 + 50.0 * t;
            let lap = (driven / 1000.0).floor() as i32;
            telem.push(TelemSample {
                t,
                et: 10.0 + t,
                lap,
                lap_start_et: if lap == 0 {
                    0.0
                } else {
                    10.0 + (1000.0 - 10.0) / 50.0
                },
            });
            if i % 5 == 0 {
                scoring.push(ScoringSample {
                    t,
                    lap_dist: driven % 1000.0,
                    track_length: 1000.0,
                });
            }
        }
        let laps = split_laps(&telem, &scoring);
        assert_eq!(laps.len(), 2);
        assert!(laps[0].x_dist[0] < 50.0);
        assert!(!laps[0].complete);
    }

    #[test]
    fn exit_frame_with_a_later_lap_start_is_dropped() {
        let (mut telem, scoring) = session();
        let last = *telem.last().unwrap();
        telem.push(TelemSample {
            t: last.t + 5.0,
            et: last.et + 0.1,
            lap: last.lap + 1,
            lap_start_et: last.et + 0.105,
        });
        let laps = split_laps(&telem, &scoring);
        assert_eq!(laps.len(), 3);
    }

    #[test]
    fn unwraps_across_the_line() {
        let s = |t, d| ScoringSample {
            t,
            lap_dist: d,
            track_length: 1000.0,
        };
        let u = unwrapped_distance(&[s(0.0, 900.0), s(1.0, 990.0), s(2.0, 30.0), s(3.0, 120.0)]);
        assert_eq!(u, vec![900.0, 990.0, 1030.0, 1120.0]);
    }

    #[test]
    fn empty_input() {
        assert!(split_laps(&[], &[]).is_empty());
    }
}
