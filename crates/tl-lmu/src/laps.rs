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

/// Unwraps the distance along the track across the finish line, one scoring
/// sample at a time (adds the track length whenever the distance drops by
/// more than half a lap).
#[derive(Debug, Clone, Copy, Default)]
pub struct Unwrapper {
    offset: f64,
    prev: Option<f64>,
}

impl Unwrapper {
    pub fn push(&mut self, lap_dist: f64, track_length: f64) -> f64 {
        if let Some(p) = self.prev
            && track_length > 0.0
        {
            if lap_dist < p - track_length / 2.0 {
                self.offset += track_length;
            } else if lap_dist > p + track_length / 2.0 {
                self.offset -= track_length; // backwards across the line
            }
        }
        self.prev = Some(lap_dist);
        lap_dist + self.offset
    }
}

/// Distance along the track unwrapped across the finish line.
fn unwrapped_distance(scoring: &[ScoringSample]) -> Vec<f64> {
    let mut u = Unwrapper::default();
    scoring
        .iter()
        .map(|s| u.push(s.lap_dist, s.track_length))
        .collect()
}

/// Whole laps before a lap that starts at unwrapped distance `d0`. A lap
/// that starts at the line may begin a little before it (scoring is only
/// ~5 Hz); an out lap starts anywhere and keeps its distance from the line.
fn lap_base(d0: f64, track_length: f64) -> f64 {
    if track_length > 0.0 && d0.is_finite() {
        let laps = d0 / track_length;
        if laps.fract() > 1.0 - LINE_TOLERANCE {
            laps.ceil() * track_length
        } else {
            laps.floor() * track_length
        }
    } else {
        d0
    }
}

/// Whether telemetry sample `s` starts a new lap (or a new session) after the
/// previous sample, which had lap `lap`, lap start `lap_start_et` and session
/// time `et`.
fn is_new_lap(lap: i32, lap_start_et: f64, et: f64, s: TelemSample) -> bool {
    s.lap != lap || s.lap_start_et != lap_start_et || s.et < et - ET_RESET_S
}

/// Whether a lap counts as complete: the next lap follows it directly, it
/// was recorded from its start, started at the line and reached it again.
#[allow(clippy::too_many_arguments)]
fn is_complete(
    lap: i32,
    lap_start_et: f64,
    first_et: f64,
    last_et: f64,
    first_dist: Option<f64>,
    last_dist: Option<f64>,
    next_lap: i32,
    next_start: f64,
    track_length: f64,
) -> bool {
    let follows = lap.checked_add(1) == Some(next_lap) && next_start > lap_start_et;
    let ended = last_et <= next_start + LAP_JOIN_S;
    let started = first_et - lap_start_et <= START_COVERED_S;
    let from_line = track_length <= 0.0
        || (first_dist.is_some_and(|d| d < LINE_TOLERANCE * track_length)
            && last_dist.is_some_and(|d| d > (1.0 - LINE_TOLERANCE) * track_length));
    follows && ended && started && from_line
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
        if is_new_lap(a.lap, a.lap_start_et, a.et, b) {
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
            let base = lap_base(dist[frames.start], track_length);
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
        if is_complete(
            lap.lap,
            lap.lap_start_et,
            telem[lap.frames.start].et,
            telem[lap.frames.end - 1].et,
            lap.x_dist.first().copied(),
            lap.x_dist.last().copied(),
            laps[i + 1].lap,
            next_start,
            track_length,
        ) {
            let time = next_start - lap.lap_start_et;
            laps[i].complete = true;
            laps[i].time = time;
        }
    }
    laps
}

/// Where the current lap is, after one more telemetry sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LapStep {
    /// Changes with every new lap.
    pub id: u64,
    /// Time since the lap started (s).
    pub time: f64,
    /// Distance from the line (m, never decreasing): the decoder's `x_dist`.
    pub dist: f64,
    /// Lap time of the previous lap, reported once when the next one starts
    /// right after it and the previous one counts as complete.
    pub completed: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct LiveLap {
    lap: i32,
    lap_start_et: f64,
    first_et: f64,
    last_et: f64,
    base: f64,
    first_dist: Option<f64>,
    max_dist: f64,
}

/// [`split_laps`] one telemetry sample at a time, for live timing: the same
/// lap boundaries, distance axis and rules for complete laps.
#[derive(Debug, Default)]
pub struct LapTracker {
    id: u64,
    lap: Option<LiveLap>,
}

impl LapTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a telemetry sample; `dist` is the unwrapped distance along the
    /// track at that moment ([`Unwrapper`], NaN if unknown).
    pub fn push(&mut self, s: TelemSample, dist: f64, track_length: f64) -> LapStep {
        let mut completed = None;
        let new_lap = self
            .lap
            .is_none_or(|l| is_new_lap(l.lap, l.lap_start_et, l.last_et, s));
        if new_lap {
            if let Some(l) = self.lap
                && is_complete(
                    l.lap,
                    l.lap_start_et,
                    l.first_et,
                    l.last_et,
                    l.first_dist,
                    Some(l.max_dist),
                    s.lap,
                    s.lap_start_et,
                    track_length,
                )
            {
                completed = Some(s.lap_start_et - l.lap_start_et);
            }
            if self.lap.is_some() {
                self.id += 1;
            }
            self.lap = Some(LiveLap {
                lap: s.lap,
                lap_start_et: s.lap_start_et,
                first_et: s.et,
                last_et: s.et,
                base: lap_base(dist, track_length),
                first_dist: None,
                max_dist: 0.0,
            });
        }
        let l = self.lap.as_mut().expect("set above");
        l.last_et = s.et;
        if dist.is_finite() && l.base.is_finite() {
            l.max_dist = l.max_dist.max(dist - l.base);
        }
        l.first_dist.get_or_insert(l.max_dist);
        LapStep {
            id: self.id,
            time: s.et - l.lap_start_et,
            dist: l.max_dist,
            completed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_tracker_matches_split_laps() {
        let (telem, scoring) = session();
        let laps = split_laps(&telem, &scoring);
        let mut t = LapTracker::new();
        let steps: Vec<LapStep> = telem
            .iter()
            .map(|&s| t.push(s, 400.0 + 50.0 * s.t, 1000.0))
            .collect();
        for (i, lap) in laps.iter().enumerate() {
            let ids: Vec<u64> = steps[lap.frames.clone()].iter().map(|x| x.id).collect();
            assert!(ids.iter().all(|&id| id == i as u64));
            let x = &steps[lap.frames.clone()];
            assert!((x[0].dist - lap.x_dist[0]).abs() < 1.0);
            assert!((x.last().unwrap().dist - lap.x_dist.last().unwrap()).abs() < 1.0);
        }
        let done: Vec<(u64, f64)> = steps
            .iter()
            .filter_map(|x| x.completed.map(|c| (x.id, c)))
            .collect();
        // Only the full lap: reported when the next one starts.
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].0, 2);
        assert!((done[0].1 - laps[1].time).abs() < 1e-9);
    }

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
    fn unwraps_backwards_across_the_line() {
        let mut u = Unwrapper::default();
        assert_eq!(u.push(10.0, 1000.0), 10.0);
        // Driving back over the line: the distance continues below zero.
        assert_eq!(u.push(990.0, 1000.0), -10.0);
        assert_eq!(u.push(980.0, 1000.0), -20.0);
    }

    #[test]
    fn empty_input() {
        assert!(split_laps(&[], &[]).is_empty());
    }
}
