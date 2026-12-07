use super::*;
use tl_format::test_util::temp_dir;
use tl_format::{ChunkHeader, ChunkKind, Codec};

fn chunk(count: u32, raw_len: u32) -> ChunkRef {
    ChunkRef {
        offset: 0,
        header: ChunkHeader {
            kind: ChunkKind::Frames,
            codec: Codec::None,
            page: 1,
            count,
            first_ts: 0,
            last_ts: 0,
            raw_len,
            stored_len: raw_len,
            crc: 0,
        },
    }
}

#[test]
fn frame_count_is_capped_by_payload_size() {
    // 9 bytes per frame at least (8-byte timestamp and one value byte).
    assert_eq!(frame_count(&[chunk(10, 18)]), 2);
    // The header count wins when the payload can hold it.
    assert_eq!(frame_count(&[chunk(3, 900)]), 3);
    assert_eq!(frame_count(&[chunk(3, 900), chunk(10, 18)]), 5);
    assert_eq!(frame_count(&[]), 0);
}

#[test]
fn stage_key_trims_and_rejects_empty_track() {
    assert_eq!(
        stage_key_of("acr", "  Test Stage \t"),
        Some("acr: Test Stage".to_string())
    );
    assert_eq!(stage_key_of("acr", ""), None);
    assert_eq!(stage_key_of("acr", " \t "), None);
}

#[test]
fn run_time_counts_from_clock_zero() {
    let run = |clock_zero| Run {
        index: 0,
        start: 5.0,
        clock_zero,
        dist0: 0.0,
        stage_time: 0.0,
        length: 0.0,
        finished: false,
        frames: 0..0,
        pos: 0..0,
        x_time: Arc::from(Vec::new()),
        x_dist: Arc::from(Vec::new()),
    };
    assert_eq!(run(Some(10.0)).time_of(12.5), 2.5);
    // Without a clock start the run counts from its first sample.
    assert_eq!(run(None).time_of(12.5), 7.5);
}

fn run_with(stage_time: f32, finished: bool) -> Run {
    Run {
        index: 0,
        start: 0.0,
        clock_zero: Some(0.0),
        dist0: 0.0,
        stage_time,
        length: 0.0,
        finished,
        frames: 0..0,
        pos: 0..0,
        x_time: Arc::from(Vec::new()),
        x_dist: Arc::from(Vec::new()),
    }
}

#[test]
fn fastest_finished_skips_unfinished_and_keeps_the_first_tie() {
    let items = vec![
        ("slow", run_with(5.0, true)),
        ("unfinished", run_with(3.0, false)),
        ("first", run_with(4.0, true)),
        ("tie", run_with(4.0, true)),
    ];
    assert_eq!(
        fastest_finished(items, |x| &x.1).map(|x| x.0),
        Some("first")
    );
    let none = vec![("open", run_with(1.0, false))];
    assert!(fastest_finished(none, |x| &x.1).is_none());
    let empty: Vec<Run> = Vec::new();
    assert!(fastest_finished(empty, |r| r).is_none());
}

fn header_with(car: &str, track: &str) -> Header {
    Header {
        start_unix_ms: 42,
        ..Header::test(&[], &[("game", "acr"), ("car", car), ("track", track)])
    }
}

#[test]
fn from_runs_keeps_only_valid_finished_times() {
    let h = header_with("Car", "Stage");
    let runs = [
        (0, 10.0, true),
        (1, 9.0, false),
        (2, f32::NAN, true),
        (3, 0.0, true),
        (4, f32::INFINITY, true),
        (5, 12.5, true),
    ];
    let s = RecordingSummary::from_runs(&h, runs, Some("R5".into()));
    assert_eq!(s.run_count, 6);
    let time = |index, time| RunTime { index, time };
    assert_eq!(s.finished, [time(0, 10.0), time(5, 12.5)]);
    assert_eq!((s.car.as_str(), s.track.as_str()), ("Car", "Stage"));
    assert_eq!(s.class.as_deref(), Some("R5"));
    assert_eq!(s.start_unix_ms, 42);
}

#[test]
fn best_is_lowest_and_first_wins_a_tie() {
    let h = header_with("Car", "Stage");
    let runs = [(0, 5.0, true), (1, 4.0, true), (2, 4.0, true)];
    let s = RecordingSummary::from_runs(&h, runs, None);
    assert_eq!(
        s.best(),
        Some(RunTime {
            index: 1,
            time: 4.0
        })
    );
    let none = RecordingSummary::from_runs(&h, [(0, 5.0, false)], None);
    assert_eq!(none.best(), None);
}

#[test]
fn summary_stage_matches_stage_key_of() {
    let s = RecordingSummary::from_runs(&header_with("Car", " Stage "), [], None);
    assert_eq!(s.stage(), stage_key_of("acr", " Stage "));
    let blank = RecordingSummary::from_runs(&header_with("Car", ""), [], None);
    assert_eq!(blank.stage(), None);
}

#[test]
fn find_recordings_by_extension_and_depth() {
    let root = temp_dir("tl-analysis-find");
    let deep = root.join("a").join("b");
    std::fs::create_dir_all(&deep).unwrap();
    for p in [
        root.join("one.tlr"),
        root.join("TWO.TLR"),
        root.join("note.txt"),
        root.join("a").join("three.tlr"),
        deep.join("four.tlr"),
    ] {
        std::fs::write(p, b"x").unwrap();
    }
    let mut names: Vec<String> = find_recordings(&root, 1)
        .into_iter()
        .map(|(p, meta)| {
            assert!(meta.is_file());
            p.file_name().unwrap().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    // `four.tlr` is two levels down, beyond depth 1.
    assert_eq!(names, ["TWO.TLR", "one.tlr", "three.tlr"]);
    let _ = std::fs::remove_dir_all(&root);
}
