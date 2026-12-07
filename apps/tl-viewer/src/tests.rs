//! Tests of the viewer's pure helpers on small synthetic recordings.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::Color32;
use tl_analysis::{Channel, ChannelSource, Corner, Recording, Run, Turn, ValueKind};
use tl_format::Header;

use crate::corners::{corner_label, corner_x_range, step_corner};
use crate::labels::{
    channel_label, fastest_run, file_letter, file_name, format_clock, run_label, run_name,
};
use crate::loading::{Open, RunPick, pick_run};
use crate::plots::{delta_reference, frame_at, run_ranges};
use crate::{Shown, Viewer, XAxis};

fn run(index: usize, frames: std::ops::Range<usize>, finished: bool, stage_time: f32) -> Run {
    let n = frames.len();
    Run {
        index,
        start: 0.0,
        clock_zero: Some(0.0),
        dist0: 0.0,
        stage_time,
        length: 1234.0,
        finished,
        frames,
        pos: 0..0,
        x_time: (0..n).map(|i| i as f64).collect::<Vec<_>>().into(),
        x_dist: Arc::from((0..n).map(|i| i as f64 * 10.0).collect::<Vec<_>>()),
    }
}

fn recording(runs: Vec<Run>, frames: usize) -> Recording {
    let path = PathBuf::from("rec.tlr");
    Recording {
        source: ChannelSource::new(path.clone(), 0, Vec::new()),
        path,
        header: Header {
            qpc_frequency: 1,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: Vec::new(),
            meta: Vec::new(),
        },
        channels: Vec::new(),
        frame_t: (0..frames).map(|i| i as f64).collect(),
        pos_t: Vec::new(),
        positions: Vec::new(),
        runs,
        events: Vec::new(),
        damaged_tail: None,
    }
}

#[test]
fn labels() {
    assert_eq!(format_clock(0.0), "0:00.000");
    assert_eq!(format_clock(83.25), "1:23.250");
    assert_eq!(run_name("Lap", 0, 2, false), "Lap 3");
    assert_eq!(run_name("Lap", 1, 0, true), "B1");
    assert_eq!(file_letter(27), 'B');
    assert_eq!(file_name(&PathBuf::from(r"C:\x\a.tlr")), "a.tlr");
    let r = run(0, 0..3, true, 61.5);
    assert_eq!(run_label("Run 1", &r), "Run 1: 1:01.500  1.23 km");
    let mut ch = Channel {
        page: "p",
        group: "g",
        name: "speed".into(),
        offset: 0,
        kind: ValueKind::F32,
        unit: "km/h",
        scale: 1.0,
        add: 0.0,
    };
    assert_eq!(channel_label(&ch), "speed [km/h]");
    ch.unit = "";
    assert_eq!(channel_label(&ch), "speed");
}

#[test]
fn ranges_per_run_ignore_non_finite_values() {
    let runs = [run(0, 0..3, false, 0.0), run(1, 3..5, false, 0.0)];
    let values = [1.0, f32::NAN, -2.0, 5.0, f32::INFINITY];
    assert_eq!(run_ranges(&runs, &values), [(-2.0, 1.0), (5.0, 5.0)]);
}

#[test]
fn fastest_finished_run_is_the_reference() {
    let a = Open::new(
        recording(vec![run(0, 0..2, true, 90.0), run(1, 2..4, false, 10.0)], 4),
        Vec::new(),
    );
    let b = Open::new(recording(vec![run(0, 0..2, true, 80.0)], 2), Vec::new());
    let opens = [a, b];
    assert_eq!(fastest_run(&opens), Some((1, 0)));

    let shown = |o: &'static Open, r: usize| Shown {
        open: o,
        run: &o.rec.runs[r],
        color: Color32::RED,
        name: String::new(),
    };
    let opens: &'static [Open] = Box::leak(Box::new(opens));
    // Unfinished first, then two finished: the faster finished one.
    let runs = [
        shown(&opens[0], 1),
        shown(&opens[0], 0),
        shown(&opens[1], 0),
    ];
    assert_eq!(delta_reference(&runs), Some(2));
    // No finished run: the first one.
    assert_eq!(delta_reference(&runs[..1]), Some(0));
    assert_eq!(delta_reference(&[]), None);
}

#[test]
fn cursor_maps_to_absolute_frames() {
    let r = run(1, 10..15, false, 0.0);
    assert_eq!(frame_at(&r, XAxis::Time, 2.2), Some(12));
    assert_eq!(frame_at(&r, XAxis::Distance, 1000.0), Some(14));
}

#[test]
fn decoded_channels_are_validated_and_freed() {
    let rec = recording(vec![run(0, 0..4, false, 0.0)], 4);
    let mut open = Open::new(rec, vec![(0, vec![1.0; 4]), (1, vec![1.0; 3])]);
    assert!(open.data.contains_key(&0));
    assert!(!open.data.contains_key(&1), "wrong length is rejected");
    assert!(open.failed.contains(&1));
    assert_eq!(open.ranges[&0], [(1.0, 1.0)]);

    // Unticking frees the values and forgets the failure (retried when ticked again).
    open.retain_channels(&HashSet::new());
    assert!(open.data.is_empty() && open.ranges.is_empty() && open.failed.is_empty());
}

#[test]
fn corner_ranges_follow_the_axis() {
    // The helper run has 10 m and 1 s per sample: time is distance / 10.
    let r = run(0, 0..11, true, 0.0);
    let c = Corner {
        number: 3,
        turn: Turn::Left,
        angle_deg: 85.4,
        entry: 30.0,
        apex: 50.0,
        exit: 70.0,
        start: 25.0,
        end: 75.0,
        apex_pos: [0.0, 0.0],
    };
    assert_eq!(corner_x_range(&c, &r, XAxis::Distance), Some((25.0, 75.0)));
    assert_eq!(corner_x_range(&c, &r, XAxis::Time), Some((2.5, 7.5)));
    // The corner ends past the distance driven: no time range.
    let late = Corner {
        end: 150.0,
        ..c.clone()
    };
    assert_eq!(corner_x_range(&late, &r, XAxis::Time), None);
    assert_eq!(corner_label(&c), "T3  L 85°");
}

#[test]
fn corner_steps_stop_at_both_ends() {
    assert_eq!(step_corner(None, 0, true), None);
    assert_eq!(step_corner(Some(0), 0, false), None);
    assert_eq!(step_corner(None, 3, true), Some(0));
    assert_eq!(step_corner(None, 3, false), Some(2));
    assert_eq!(step_corner(Some(1), 3, true), Some(2));
    assert_eq!(step_corner(Some(1), 3, false), Some(0));
    assert_eq!(step_corner(Some(2), 3, true), None);
    assert_eq!(step_corner(Some(0), 3, false), None);
}

#[test]
fn corner_times_per_run_and_missing_corner() {
    // Reference: 10 m and 1 s per sample. The slow run takes 1.5 s per sample.
    let fast = run(0, 0..31, true, 0.0);
    let mut slow = run(1, 0..31, true, 0.0);
    slow.x_time = Arc::from((0..31).map(|i| 1.5 * i as f64).collect::<Vec<_>>());
    // This run stops at 70 m, before the corner ends.
    let short = run(2, 0..8, false, 0.0);
    let c = Corner {
        number: 1,
        turn: Turn::Right,
        angle_deg: 90.0,
        entry: 100.0,
        apex: 110.0,
        exit: 120.0,
        start: 50.0,
        end: 150.0,
        apex_pos: [0.0, 0.0],
    };
    let times = crate::corners::corner_times(std::slice::from_ref(&c), &[&fast, &slow, &short]);
    let rounded: Vec<Vec<Option<i64>>> = times
        .iter()
        .map(|row| {
            row.iter()
                .map(|t| t.map(|t| (t * 1000.0).round() as i64))
                .collect()
        })
        .collect();
    assert_eq!(rounded, vec![vec![Some(10_000), Some(15_000), None]]);
    assert!(crate::corners::corner_times(&[], &[&fast]).is_empty());
}

#[test]
fn corner_marks_follow_the_axis() {
    use crate::corners::corner_marks;
    // The helper run: time is distance / 10. Its distance ends at 100 m.
    let r = run(0, 0..11, true, 0.0);
    let c = Corner {
        number: 3,
        turn: Turn::Left,
        angle_deg: 85.4,
        entry: 30.0,
        apex: 50.0,
        exit: 70.0,
        start: 25.0,
        end: 75.0,
        apex_pos: [0.0, 0.0],
    };
    // The second corner ends past the distance driven: no mark.
    let late = Corner {
        number: 4,
        apex: 60.0,
        end: 150.0,
        ..c.clone()
    };
    let m = corner_marks(&[c.clone(), late], &r, XAxis::Time);
    assert_eq!(m.len(), 1);
    assert_eq!(
        (m[0].number, m[0].x_apex, m[0].x_start, m[0].x_end),
        (3, 5.0, 2.5, 7.5)
    );
    let m = corner_marks(&[c], &r, XAxis::Distance);
    assert_eq!((m[0].x_apex, m[0].x_start, m[0].x_end), (50.0, 25.0, 75.0));
}

#[test]
fn playback_view_keeps_the_playhead_in_place() {
    use crate::playback::{PLAYHEAD_AT, follow_view};
    // The playhead sits at the same place of a view of the same width, wherever it is.
    for x in [12.0, 19.5, 5.0, 100.0] {
        let (lo, hi) = follow_view((10.0, 20.0), x).unwrap();
        assert!((hi - lo - 10.0).abs() < 1e-9);
        assert!((x - lo - PLAYHEAD_AT * 10.0).abs() < 1e-9);
    }
    assert_eq!(follow_view((10.0, 10.0), 50.0), None);
}

#[test]
fn distance_view_becomes_a_time_view() {
    use crate::playback::distance_view_to_time;
    // The helper run: 10 m per second, 0..100 m.
    let r = run(0, 0..11, true, 0.0);
    assert_eq!(distance_view_to_time((20.0, 50.0), &r), Some((2.0, 5.0)));
    // Ends past the distance driven are clamped.
    assert_eq!(distance_view_to_time((-30.0, 500.0), &r), Some((0.0, 10.0)));
    assert_eq!(distance_view_to_time((50.0, 50.0), &r), None);
}

#[test]
fn car_positions_are_interpolated() {
    use crate::map::{lerp_at, lerp_position};
    let xs = [0.0, 1.0, 2.0];
    let ys = [10.0, 20.0, 40.0];
    assert_eq!(lerp_at(&xs, &ys, 0.5), Some(15.0));
    assert_eq!(lerp_at(&xs, &ys, 1.5), Some(30.0));
    // Clamped to the ends; no samples give nothing.
    assert_eq!(lerp_at(&xs, &ys, -1.0), Some(10.0));
    assert_eq!(lerp_at(&xs, &ys, 9.0), Some(40.0));
    assert_eq!(lerp_at(&[], &[], 1.0), None);

    let pos_t = [0.0, 0.1, 5.0];
    let positions = [[0.0, 0.0], [10.0, 20.0], [100.0, 100.0]];
    assert_eq!(lerp_position(&pos_t, &positions, 0.05), Some([5.0, 10.0]));
    // Across a long gap the nearest sample is used, not a line through it.
    assert_eq!(lerp_position(&pos_t, &positions, 1.0), Some([10.0, 20.0]));
    assert_eq!(lerp_position(&pos_t, &positions, 4.9), Some([100.0, 100.0]));
    assert_eq!(lerp_position(&[], &[], 1.0), None);
}

#[test]
fn picked_run_is_found_by_index_or_time() {
    let runs = [
        run(0, 0..2, true, 90.0),
        run(1, 2..4, false, 80.0),
        run(2, 4..6, true, 80.0),
    ];
    let pick = |index, time| RunPick { index, time };
    // Exact index and time.
    assert_eq!(pick_run(&runs, pick(0, 90.003)), Some(0));
    // The index shifted: found by time.
    assert_eq!(pick_run(&runs, pick(5, 80.02)), Some(2));
    // Unfinished run at the index: the finished one with that time.
    assert_eq!(pick_run(&runs, pick(1, 80.0)), Some(2));
    // Nothing near enough.
    assert_eq!(pick_run(&runs, pick(0, 85.0)), None);
    assert_eq!(pick_run(&runs, pick(0, 90.1)), None);
}

#[test]
fn reopening_the_open_file_with_a_pick_does_not_reload() {
    let rec = recording(vec![run(0, 0..2, true, 90.0), run(1, 2..4, true, 80.0)], 4);
    let mut viewer = Viewer::for_bench(vec![Open::new(rec, Vec::new())], Vec::new());
    let ctx = eframe::egui::Context::default();
    let path = PathBuf::from("rec.tlr");
    let pick = Some(RunPick {
        index: 1,
        time: 80.0,
    });
    viewer.open_file_at(&ctx, path.clone(), false, pick);
    assert!(viewer.loading.is_empty());
    assert_eq!(viewer.opens[0].shown, [false, true]);
    assert!(viewer.reset_view);
    // Added: the run is ticked, the others stay as they are.
    viewer.open_file_at(
        &ctx,
        path,
        true,
        Some(RunPick {
            index: 0,
            time: 90.0,
        }),
    );
    assert!(viewer.loading.is_empty());
    assert_eq!(viewer.opens[0].shown, [true, true]);
}
