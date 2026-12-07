use super::*;

/// The live tracker finds the same runs, finishes and times as the
/// recording decoder.
fn assert_tracker_matches(s: &[GfxSample]) {
    let spans = split_runs(s);
    let mut t = RunTracker::new();
    let steps: Vec<RunStep> = s.iter().map(|&g| t.push(g)).collect();
    for span in &spans {
        let ids: Vec<u64> = steps[span.gfx.clone()].iter().map(|x| x.id).collect();
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "one id per run");
        let finishes: Vec<f64> = steps[span.gfx.clone()]
            .iter()
            .filter_map(|x| x.finished)
            .collect();
        if span.finished {
            assert_eq!(finishes, vec![f64::from(span.stage_time)]);
        } else {
            assert!(finishes.is_empty());
        }
        let last = steps[span.gfx.end - 1];
        assert!(last.dist >= f64::from(span.length) - 1e-3);
    }
    let mut ids: Vec<u64> = steps.iter().map(|x| x.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), spans.len());
}

#[test]
fn live_tracker_matches_split_runs() {
    let restart = vec![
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
    assert_tracker_matches(&restart);
    let finished = vec![
        g(0.0, 0.0, 223.0),
        g(1.0, 0.5, 230.0),
        g(3.5, 3.0, 300.0),
        g(4.5, 3.0, 310.0),
        g(6.5, 3.0, 315.0),
        g(7.0, 3.0, 316.0),
    ];
    assert_tracker_matches(&finished);
    assert_tracker_matches(&finished[..4]);

    let mut t = RunTracker::new();
    let steps: Vec<RunStep> = restart.iter().map(|&s| t.push(s)).collect();
    assert_eq!(steps[1].time, None, "countdown");
    assert_eq!(steps[2].time, Some(0.5));
    assert_eq!(steps[4].dist, 77.0, "from the distance before the start");
}

#[test]
fn parses_clock_units() {
    let units: Vec<u16> = "03:20.410\0junk".encode_utf16().collect();
    assert!((parse_clock_units(units).unwrap() - 200.41).abs() < 1e-3);
    assert_eq!(parse_clock_units([0]), None);
    let accented: Vec<u16> = "1:0\u{e9}".encode_utf16().collect();
    assert_eq!(parse_clock_units(accented), None);
}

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
    assert!(!runs[0].finished && !runs[1].finished);
}

#[test]
fn stopped_clock_with_frames_means_finished() {
    // Drive, cross the line at clock 3.0, keep rolling for 3 s.
    let finished = vec![
        g(0.0, 0.0, 223.0),
        g(1.0, 0.5, 230.0),
        g(3.5, 3.0, 300.0),
        g(4.5, 3.0, 310.0),
        g(6.5, 3.0, 315.0),
    ];
    let r = &split_runs(&finished)[0];
    assert!(r.finished);
    assert_eq!(r.stage_time, 3.0);
    assert_eq!(r.length, 300.0 - 223.0, "length up to the finish line");

    // Clock still running at the end (restart or exit): not finished.
    let running = &finished[..3];
    assert!(!split_runs(running)[0].finished);
    // Clock stopped only briefly (last frame before a pause): not finished.
    let brief = vec![g(0.0, 0.0, 223.0), g(1.0, 1.0, 240.0), g(1.5, 1.0, 241.0)];
    assert!(!split_runs(&brief)[0].finished);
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
