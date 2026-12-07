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

/// The loop `split_laps` used before it shared `running_max_from`.
fn old_x_dist(dist: &[f64], base: f64) -> Vec<f64> {
    let mut max = 0.0f64;
    dist.iter()
        .map(|&d| {
            if d.is_finite() {
                max = max.max(d - base);
            }
            max
        })
        .collect()
}

#[test]
fn lap_x_dist_matches_the_old_loop() {
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let dist = [
        nan, 5.0, -3.0, 10.0, nan, 7.0, inf, 12.0, -inf, 30.0, 1e6, nan,
    ];
    for base in [0.0, 4.0, -8.0, 1000.0, nan, inf, -inf] {
        let (new, old) = (lap_x_dist(&dist, base), old_x_dist(&dist, base));
        assert_eq!(new.len(), old.len());
        for (n, o) in new.iter().zip(&old) {
            assert!(
                n == o || (n.is_nan() && o.is_nan()),
                "base {base}: {n} vs {o}"
            );
        }
    }
    assert!(lap_x_dist(&[], 0.0).is_empty());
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
