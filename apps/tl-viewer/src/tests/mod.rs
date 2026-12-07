//! Tests of the viewer's pure helpers on small synthetic recordings.

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::Color32;

use crate::labels::fastest_run;
use crate::loading::{Open, RunPick, pick_run};
use crate::plots::{delta_reference, frame_at, run_ranges};
use crate::{Shown, Viewer, XAxis};

mod bench;
pub(crate) mod util;

use util::{recording, run};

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
