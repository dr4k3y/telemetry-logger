//! Corner detection from the driven line. A corner is a stretch of the
//! path where the heading turns steadily. It is found from the track
//! geometry alone, so it works for any game that records positions. The
//! constants are tuned on ACR stages and LMU circuits.

use std::f64::consts::TAU;

use crate::recording::{Recording, Run};
use crate::series::{nearest_index, time_at_distance};

/// Longest run (m) that is resampled. A longer or non-finite span is bad data.
const MAX_RUN_M: f64 = 100_000.0;
/// Distance between the samples the path is resampled to (m).
const RESAMPLE_STEP_M: f64 = 2.0;
/// Length of the centred moving average over heading and curvature (m).
const SMOOTH_M: f64 = 10.0;
/// Smallest |curvature| (1/m) that counts as turning, a 500 m radius.
/// Gentler bends are left out. 300 m missed Monza's Curva Grande.
const MIN_CURVATURE: f64 = 1.0 / 500.0;
/// Turns to the same side closer than this (m) are one corner.
const MERGE_GAP_M: f64 = 20.0;
/// Smallest heading change (degrees) of a turn that is a corner.
const MIN_ANGLE_DEG: f64 = 30.0;
/// Zoom range starts this far before the corner's entry (m).
const LEAD_M: f64 = 100.0;
/// Zoom range ends this far after the corner's exit (m).
const TRAIL_M: f64 = 50.0;

/// Direction of a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Left,
    Right,
}

/// One corner of a run. Distances are run distance (`Run::x_dist`, m).
#[derive(Debug, Clone, PartialEq)]
pub struct Corner {
    /// 1-based, in driving order.
    pub number: usize,
    pub turn: Turn,
    /// Heading change through the corner (degrees, > 0).
    pub angle_deg: f64,
    /// Where the turn starts, is sharpest and ends.
    pub entry: f64,
    pub apex: f64,
    pub exit: f64,
    /// Corner segment: the zoom range, and the range of its corner time.
    pub start: f64,
    pub end: f64,
    /// Map position `[east, north]` of the apex.
    pub apex_pos: [f64; 2],
}

/// A run of samples turning to the same side. Segment indices, inclusive.
struct Zone {
    first: usize,
    last: usize,
    left: bool,
}

/// Position samples of `run` as (run distance, `[east, north]`) pairs. Each
/// sample takes the distance of the run frame nearest to it in time.
/// Non-finite values are skipped.
pub fn run_path(rec: &Recording, run: &Run) -> (Vec<f64>, Vec<[f32; 2]>) {
    let frame_t = rec.frame_t.get(run.frames.clone()).unwrap_or_default();
    let mut dist = Vec::new();
    let mut pos = Vec::new();
    for gi in run.pos.clone() {
        let (Some(&t), Some(&p)) = (rec.pos_t.get(gi), rec.positions.get(gi)) else {
            continue;
        };
        if !t.is_finite() || !p[0].is_finite() || !p[1].is_finite() {
            continue;
        }
        let Some(&d) = nearest_index(frame_t, t).and_then(|j| run.x_dist.get(j)) else {
            continue;
        };
        if d.is_finite() {
            dist.push(d);
            pos.push(p);
        }
    }
    (dist, pos)
}

/// Corners of `run`: [`run_path`] followed by [`find_corners`].
pub fn run_corners(rec: &Recording, run: &Run) -> Vec<Corner> {
    let (dist, pos) = run_path(rec, run);
    find_corners(&dist, &pos)
}

/// Corners of a path given as run distance (m, sorted) and positions
/// `[east, north]` (north up). Empty for paths with fewer than three usable
/// samples, or that do not move.
pub fn find_corners(dist: &[f64], pos: &[[f32; 2]]) -> Vec<Corner> {
    let Some((s, pts)) = resample(dist, pos) else {
        return Vec::new();
    };
    let half = smooth_half();
    let heading = smooth(&unwrapped_headings(&pts), half);
    let m = heading.len();
    // Curvature per segment: heading change over the neighbouring segments.
    let raw_k: Vec<f64> = (0..m)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(1), (i + 1).min(m - 1));
            (heading[hi] - heading[lo]) / ((hi - lo) as f64 * RESAMPLE_STEP_M)
        })
        .collect();
    let k = smooth(&raw_k, half);

    let mut corners = Vec::new();
    for z in turning_zones(&k, &s) {
        let angle_deg = (heading[z.last] - heading[z.first]).abs().to_degrees();
        if angle_deg < MIN_ANGLE_DEG {
            continue;
        }
        let entry = s[z.first];
        let exit = s[z.last + 1];
        let apex_seg = apex_segment(&z, &k);
        let apex = (s[apex_seg] + s[apex_seg + 1]) / 2.0;
        let (a, b) = (pts[apex_seg], pts[apex_seg + 1]);
        corners.push(Corner {
            number: corners.len() + 1,
            turn: if z.left { Turn::Left } else { Turn::Right },
            angle_deg,
            entry,
            apex,
            exit,
            start: (entry - LEAD_M).max(s[0]),
            end: (exit + TRAIL_M).min(s[m]),
            apex_pos: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
        });
    }
    // Overlapping zoom ranges of neighbours meet halfway between them.
    for i in 1..corners.len() {
        if corners[i - 1].end > corners[i].start {
            let boundary = (corners[i - 1].exit + corners[i].entry) / 2.0;
            corners[i - 1].end = boundary;
            corners[i].start = boundary;
        }
    }
    corners
}

/// Time (s) the run spent between distances `start` and `end` (m). `None`
/// if either end lies outside the distance driven.
pub fn segment_time(x_dist: &[f64], x_time: &[f64], start: f64, end: f64) -> Option<f64> {
    let t0 = time_at_distance(x_dist, x_time, start)?;
    let t1 = time_at_distance(x_dist, x_time, end)?;
    Some(t1 - t0)
}

/// Samples the path every [`RESAMPLE_STEP_M`] metres, interpolating the
/// position. Non-finite samples and samples that do not grow the distance
/// are dropped. Returns the distances and the points (at least 3 of each),
/// or `None` for a run longer than [`MAX_RUN_M`].
fn resample(dist: &[f64], pos: &[[f32; 2]]) -> Option<(Vec<f64>, Vec<[f64; 2]>)> {
    let mut raw: Vec<(f64, [f64; 2])> = Vec::with_capacity(dist.len().min(pos.len()));
    for (&d, p) in dist.iter().zip(pos) {
        let q = [f64::from(p[0]), f64::from(p[1])];
        if !d.is_finite() || !q[0].is_finite() || !q[1].is_finite() {
            continue;
        }
        if raw.last().is_some_and(|&(last, _)| d <= last) {
            continue;
        }
        raw.push((d, q));
    }
    let (&(d0, _), &(dn, _)) = (raw.first()?, raw.last()?);
    let span = dn - d0;
    if !span.is_finite() || span > MAX_RUN_M {
        return None;
    }
    // The span is at most `MAX_RUN_M`, so the count is small.
    let count = ((span / RESAMPLE_STEP_M).floor() as usize).checked_add(1)?;
    if count < 3 {
        return None;
    }
    let mut s = Vec::with_capacity(count);
    let mut pts = Vec::with_capacity(count);
    for k in 0..count {
        let t = d0 + k as f64 * RESAMPLE_STEP_M;
        // `raw` has at least two points here, so the clamp range is valid.
        let i = raw.partition_point(|&(d, _)| d < t).clamp(1, raw.len() - 1);
        let ((da, a), (db, b)) = (raw[i - 1], raw[i]);
        let f = ((t - da) / (db - da)).clamp(0.0, 1.0);
        s.push(t);
        pts.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
    }
    Some((s, pts))
}

/// Heading (rad) of every segment between two points, unwrapped so that
/// it changes continuously across ±π.
fn unwrapped_headings(pts: &[[f64; 2]]) -> Vec<f64> {
    let mut out = Vec::with_capacity(pts.len().saturating_sub(1));
    let mut prev: Option<f64> = None;
    let mut h = 0.0;
    for w in pts.windows(2) {
        let raw = (w[1][1] - w[0][1]).atan2(w[1][0] - w[0][0]);
        h = match prev {
            None => raw,
            Some(p) => h + wrap_angle(raw - p),
        };
        prev = Some(raw);
        out.push(h);
    }
    out
}

/// `a` moved into [-π, π).
fn wrap_angle(a: f64) -> f64 {
    a - TAU * ((a + TAU / 2.0) / TAU).floor()
}

/// Half the window of the moving average, in samples (about [`SMOOTH_M`]).
fn smooth_half() -> usize {
    (SMOOTH_M / RESAMPLE_STEP_M).round() as usize / 2
}

/// Centred moving average. Near the ends the window shrinks.
fn smooth(v: &[f64], half: usize) -> Vec<f64> {
    (0..v.len())
        .map(|i| {
            let lo = i.saturating_sub(half);
            let hi = (i + half).min(v.len() - 1);
            v[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64
        })
        .collect()
}

/// Segments with |curvature| of at least [`MIN_CURVATURE`], split where the
/// sign changes. Same-sign zones close together are merged.
fn turning_zones(k: &[f64], s: &[f64]) -> Vec<Zone> {
    let mut zones: Vec<Zone> = Vec::new();
    let mut i = 0;
    while i < k.len() {
        if k[i].abs() < MIN_CURVATURE {
            i += 1;
            continue;
        }
        let left = k[i] > 0.0;
        let first = i;
        while i < k.len() && k[i].abs() >= MIN_CURVATURE && (k[i] > 0.0) == left {
            i += 1;
        }
        let last = i - 1;
        match zones.last_mut() {
            // `s[last + 1]` is the exit of the previous zone, always in range.
            Some(prev) if prev.left == left && s[first] - s[prev.last + 1] < MERGE_GAP_M => {
                prev.last = last;
            }
            _ => zones.push(Zone { first, last, left }),
        }
    }
    zones
}

/// Segment with the greatest |curvature| in the zone. On a flat peak the
/// middle of the peak is taken, so the marker is not at its start.
fn apex_segment(z: &Zone, k: &[f64]) -> usize {
    let peak = k[z.first..=z.last]
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let top: Vec<usize> = (z.first..=z.last)
        .filter(|&i| k[i].abs() >= peak * 0.999)
        .collect();
    top[top.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One piece of a synthetic drive. Angles are in degrees, positive = left.
    enum Part {
        Straight(f64),
        Arc { radius: f64, angle_deg: f64 },
    }

    /// Drive from the origin with heading `heading0` (rad, 0 = east), sampled
    /// about every 1 m. Returns the distance (cumulative path length) and the
    /// positions.
    fn drive(heading0: f64, parts: &[Part]) -> (Vec<f64>, Vec<[f32; 2]>) {
        let (mut heading, mut e, mut n, mut d) = (heading0, 0.0_f64, 0.0_f64, 0.0_f64);
        let mut dist = vec![0.0];
        let mut pos = vec![[0.0_f32, 0.0]];
        for part in parts {
            let (len, turn_per_m) = match *part {
                Part::Straight(len) => (len, 0.0),
                Part::Arc { radius, angle_deg } => (
                    radius * angle_deg.abs().to_radians(),
                    angle_deg.signum() / radius,
                ),
            };
            let steps = len.round() as usize;
            if steps == 0 {
                continue;
            }
            let step = len / steps as f64;
            for _ in 0..steps {
                // Move along the middle of the step's heading.
                let mid = heading + turn_per_m * step / 2.0;
                e += step * mid.cos();
                n += step * mid.sin();
                heading += turn_per_m * step;
                d += step;
                dist.push(d);
                pos.push([e as f32, n as f32]);
            }
        }
        (dist, pos)
    }

    /// Deterministic noise in [-0.3, 0.3) for sample `i` and `salt`.
    fn noise(i: usize, salt: u64) -> f32 {
        let mut x = (i as u64 ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 29;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 32;
        let u = (x >> 11) as f32 / (1u64 << 53) as f32;
        (2.0 * u - 1.0) * 0.3
    }

    fn corners_of(parts: &[Part]) -> Vec<Corner> {
        let (dist, pos) = drive(0.0, parts);
        find_corners(&dist, &pos)
    }

    #[test]
    fn straight_gives_no_corner() {
        assert!(corners_of(&[Part::Straight(400.0)]).is_empty());
    }

    #[test]
    fn left_90_arc_gives_one_corner() {
        let c = corners_of(&[
            Part::Straight(200.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 90.0,
            },
            Part::Straight(200.0),
        ]);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].number, 1);
        assert_eq!(c[0].turn, Turn::Left);
        assert!((c[0].angle_deg - 90.0).abs() <= 10.0, "{c:?}");
        assert!((c[0].entry - 200.0).abs() <= 15.0, "{c:?}");
        assert!((c[0].exit - 278.0).abs() <= 15.0, "{c:?}");
        assert!(c[0].start < c[0].entry && c[0].end > c[0].exit);
    }

    #[test]
    fn right_hairpin_is_about_180_degrees() {
        let c = corners_of(&[
            Part::Straight(100.0),
            Part::Arc {
                radius: 20.0,
                angle_deg: -180.0,
            },
            Part::Straight(100.0),
        ]);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].turn, Turn::Right);
        assert!((c[0].angle_deg - 180.0).abs() <= 10.0, "{c:?}");
    }

    #[test]
    fn s_bend_gives_two_corners_in_order() {
        let c = corners_of(&[
            Part::Straight(100.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 90.0,
            },
            Part::Arc {
                radius: 50.0,
                angle_deg: -90.0,
            },
            Part::Straight(100.0),
        ]);
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!((c[0].number, c[1].number), (1, 2));
        assert_eq!(c[0].turn, Turn::Left);
        assert_eq!(c[1].turn, Turn::Right);
        assert!(c[0].end <= c[1].start, "{c:?}");
    }

    #[test]
    fn gentle_bend_gives_no_corner() {
        let c = corners_of(&[
            Part::Straight(100.0),
            Part::Arc {
                radius: 1000.0,
                angle_deg: 15.0,
            },
            Part::Straight(100.0),
        ]);
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn noisy_90_arc_still_gives_one_corner() {
        let (dist, mut pos) = drive(
            0.0,
            &[
                Part::Straight(200.0),
                Part::Arc {
                    radius: 50.0,
                    angle_deg: 90.0,
                },
                Part::Straight(200.0),
            ],
        );
        for (i, p) in pos.iter_mut().enumerate() {
            p[0] += noise(i, 0x1);
            p[1] += noise(i, 0x2);
        }
        let c = find_corners(&dist, &pos);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].turn, Turn::Left);
    }

    #[test]
    fn stadium_loop_gives_two_corners() {
        let c = corners_of(&[
            Part::Straight(100.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 180.0,
            },
            Part::Straight(100.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 180.0,
            },
            Part::Straight(100.0),
        ]);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c.iter().all(|x| x.turn == Turn::Left));
    }

    #[test]
    fn heading_across_pi_is_unwrapped() {
        // Heading goes from 170 degrees to 260 degrees, across ±π.
        let (dist, pos) = drive(
            170.0_f64.to_radians(),
            &[
                Part::Straight(100.0),
                Part::Arc {
                    radius: 50.0,
                    angle_deg: 90.0,
                },
                Part::Straight(100.0),
            ],
        );
        let c = find_corners(&dist, &pos);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].turn, Turn::Left);
        assert!((c[0].angle_deg - 90.0).abs() <= 10.0, "{c:?}");
    }

    #[test]
    fn degenerate_input_gives_no_corner() {
        assert!(find_corners(&[], &[]).is_empty());
        assert!(find_corners(&[0.0], &[[1.0, 2.0]]).is_empty());
        // The path does not move.
        assert!(find_corners(&[0.0; 10], &[[1.0, 2.0]; 10]).is_empty());
        // Positions move but the distance never grows.
        let moving: Vec<[f32; 2]> = (0..10).map(|i| [i as f32, 0.0]).collect();
        assert!(find_corners(&[5.0; 10], &moving).is_empty());
    }

    #[test]
    fn huge_distance_sample_is_rejected() {
        let dist = [0.0, 1.0, 1.0e18];
        let pos = [[0.0_f32, 0.0], [1.0, 0.0], [2.0, 0.0]];
        assert!(find_corners(&dist, &pos).is_empty());
        assert!(resample(&dist, &pos).is_none());
        assert!(resample(&[0.0, f64::MAX], &pos[..2]).is_none());
    }

    #[test]
    fn segment_time_is_inside_the_distance_driven() {
        // 10 m/s over 100 m.
        let x_dist: Vec<f64> = (0..=100).map(f64::from).collect();
        let x_time: Vec<f64> = x_dist.iter().map(|d| d / 10.0).collect();
        let t = segment_time(&x_dist, &x_time, 10.0, 30.0).unwrap();
        assert!((t - 2.0).abs() < 1e-9, "{t}");
        assert_eq!(segment_time(&x_dist, &x_time, -5.0, 30.0), None);
        assert_eq!(segment_time(&x_dist, &x_time, 50.0, 150.0), None);
        assert_eq!(segment_time(&[], &[], 0.0, 1.0), None);
    }
}
