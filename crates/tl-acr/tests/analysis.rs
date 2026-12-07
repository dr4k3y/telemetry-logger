//! Open a synthetic ACR recording with a restart through the ACR decoder and
//! check timelines, runs and lazily loaded channels.

use std::fs::File;
use std::io::BufWriter;

use tl_acr::{Graphics, Physics};
use tl_analysis::GameDecoder;
use tl_format::test_util::temp_dir;
use tl_format::{Header, Writer};
use zerocopy::{FromZeros, IntoBytes};

mod common;

use common::{page_specs, set_clock};

const FREQ: i64 = 1_000_000;

/// Writes a recording with two runs of 10 s for car `car`. With
/// `stop_clock_at`, the clock of the first run stops after that many
/// seconds of driving, so the run counts as finished.
fn write_recording(path: &std::path::Path, car: &str, stop_clock_at: Option<f64>) {
    write_recording_with(path, car, stop_clock_at, &[]);
}

/// As `write_recording`, with extra header entries.
fn write_recording_with(
    path: &std::path::Path,
    car: &str,
    stop_clock_at: Option<f64>,
    extra: &[(&str, &str)],
) {
    let mut header = Header {
        qpc_frequency: FREQ as u64,
        ..Header::test(
            &page_specs(),
            &[
                ("game", "acr"),
                ("layout", "acc-1.8"),
                ("car", car),
                ("track", "Test Stage"),
            ],
        )
    };
    for (k, v) in extra {
        header.meta.push((k.to_string(), v.to_string()));
    }
    let mut w = Writer::new(BufWriter::new(File::create(path).unwrap()), &header, 1).unwrap();

    // Two runs of 10 s: 1 s countdown, then 20 m/s. Physics 100 Hz, graphics 10 Hz.
    // Run 2 starts at t = 12 s after a 2 s pause.
    let (mut pts, mut pdata, mut gts, mut gdata) = (vec![], vec![], vec![], vec![]);
    for (run, t0) in [(0, 0.0f64), (1, 12.0)] {
        for i in 0..1000 {
            let t = t0 + f64::from(i) * 0.01;
            let driving = (t - t0 - 1.0).max(0.0);
            let mut p = Physics::new_zeroed();
            p.packet_id = i;
            p.speed_kmh = if driving > 0.0 { 72.0 } else { 0.0 };
            p.gear = 2 + run;
            pts.push((t * FREQ as f64) as i64);
            pdata.extend_from_slice(p.as_bytes());
            if i % 10 == 0 {
                let mut g = Graphics::new_zeroed();
                g.packet_id = i / 10;
                let shown = match (run, stop_clock_at) {
                    (0, Some(stop)) => driving.min(stop),
                    _ => driving,
                };
                set_clock(&mut g, shown as f32);
                g.distance_traveled = 200.0 + (driving * 20.0) as f32;
                g.car_coordinates[0] = [driving as f32, 0.0, -(driving as f32)];
                gts.push((t * FREQ as f64) as i64);
                gdata.extend_from_slice(g.as_bytes());
            }
        }
    }
    w.write_frames(0, &pts, &pdata).unwrap();
    w.write_frames(1, &gts, &gdata).unwrap();
    w.finish(&[]).unwrap();
}

#[test]
fn opens_recording_and_splits_runs() {
    let dir = temp_dir("tl-analysis-test");
    let path = dir.join("rec.tlr");
    write_recording(&path, "Test Car", None);

    let (rec, pre) = tl_acr::analysis::DECODER
        .open(
            &path,
            &["speed_kmh".to_string(), "no_such_channel".to_string()],
        )
        .unwrap();
    let speed = rec.channels[rec.channel_index("speed_kmh").unwrap()].clone();
    assert_eq!(pre.len(), 1, "unknown names are skipped");
    assert_eq!(pre[0].0, rec.channel_index("speed_kmh").unwrap());
    let pre: Vec<Vec<f32>> = pre.into_iter().map(|(_, v)| v).collect();
    assert_eq!(rec.game(), "acr");

    assert_eq!(rec.car(), "Test Car");
    // Stage identity (decides which recordings can be compared), also from the header alone.
    assert_eq!(rec.stage().as_deref(), Some("acr: Test Stage"));
    assert_eq!(
        tl_analysis::read_info(&path).and_then(|i| i.stage),
        rec.stage()
    );
    assert_eq!(
        tl_analysis::read_info(&dir.join("missing.tlr")).and_then(|i| i.stage),
        None
    );
    let info = tl_analysis::read_info(&path).unwrap();
    assert_eq!((info.game.as_str(), info.stage), ("acr", rec.stage()));
    assert_eq!(tl_analysis::read_info(&dir.join("missing.tlr")), None);
    assert_eq!(
        (info.car.as_str(), info.track.as_str(), info.start_unix_ms),
        ("Test Car", "Test Stage", 0)
    );
    assert_eq!(rec.frame_t.len(), 2000);
    assert_eq!(rec.pos_t.len(), 200);
    assert_eq!(pre[0].len(), 2000);
    assert_eq!(pre[0][500], 72.0);

    assert_eq!(rec.runs.len(), 2);
    let (a, b) = (&rec.runs[0], &rec.runs[1]);
    assert_eq!(a.frames, 0..1000);
    assert_eq!(b.frames, 1000..2000);
    assert!((a.clock_zero.unwrap() - 1.0).abs() < 0.02);
    assert!((b.clock_zero.unwrap() - 13.0).abs() < 0.02);
    assert!((a.stage_time - 8.9).abs() < 0.02);
    assert!((a.length - 178.0).abs() < 1.0);
    // Distance axis starts at 0 when the clock starts and never decreases.
    assert!(a.x_dist.windows(2).all(|w| w[0] <= w[1]));
    assert!((b.x_dist[999] - 178.0).abs() < 1.0);
    assert!((b.x_time[0] + 1.0).abs() < 0.02);

    // Lazy loading gives the same values.
    let gear = rec.channels[rec.channel_index("gear").unwrap()].clone();
    let loaded = rec.source.load(&[gear, speed]).unwrap();
    assert_eq!(loaded[0][10], 1.0);
    assert_eq!(loaded[0][1500], 2.0);
    assert_eq!(loaded[1], pre[0]);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn summarize_prefers_the_header_class() {
    let dir = temp_dir("tl-acr-test-class");
    let path = dir.join("rec.tlr");
    let class_of = |car: &str, extra: &[(&str, &str)]| {
        write_recording_with(&path, car, None, extra);
        tl_acr::analysis::DECODER.summarize(&path).unwrap().class
    };
    // The header class wins, even for an unknown car.
    assert_eq!(
        class_of("Test Car", &[("class", "R5")]).as_deref(),
        Some("R5")
    );
    assert_eq!(
        class_of("Skoda Fabia RS Rally2", &[("class", "R5")]).as_deref(),
        Some("R5")
    );
    // An invalid header class falls back to the car lookup.
    assert_eq!(
        class_of("Skoda Fabia RS Rally2", &[("class", "Nonsense")]).as_deref(),
        Some("Rally2")
    );
    assert_eq!(class_of("Test Car", &[("class", "Nonsense")]), None);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn summarize_agrees_with_open() {
    let dir = temp_dir("tl-acr-test-summary");

    // Unknown car: no class. Known car: its class.
    for (car, class) in [
        ("Test Car", None),
        ("Skoda Fabia RS Rally2", Some("Rally2")),
    ] {
        let path = dir.join("rec.tlr");
        write_recording(&path, car, Some(6.0));
        let (rec, _) = tl_acr::analysis::DECODER.open(&path, &[]).unwrap();
        let summary = tl_acr::analysis::DECODER.summarize(&path).unwrap();

        assert_eq!(summary.run_count, rec.runs.len());
        assert_eq!(summary.run_count, 2);
        let from_open: Vec<(usize, f32)> = rec
            .runs
            .iter()
            .filter(|r| r.finished)
            .map(|r| (r.index, r.stage_time))
            .collect();
        let from_summary: Vec<(usize, f32)> =
            summary.finished.iter().map(|r| (r.index, r.time)).collect();
        assert_eq!(from_summary, from_open);
        assert_eq!(from_open.len(), 1, "the first run is finished");
        assert!((from_open[0].1 - 6.0).abs() < 0.02);
        // The whole summary is what `of` makes from the opened recording.
        let expected = tl_analysis::RecordingSummary::of(&rec, class.map(str::to_string));
        assert_eq!(summary, expected);
        assert_eq!(summary.class.as_deref(), class);
        assert_eq!(summary.car, car);
    }
    assert_eq!(
        tl_acr::analysis::DECODER.car_classes(),
        tl_acr::cars::CLASSES
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// The wrong-game and wrong-layout cases are covered by `tl-analysis`
/// (`check_game_reports_wrong_and_missing_values`); this checks the wiring.
#[test]
fn rejects_a_recording_of_another_game() {
    let dir = temp_dir("tl-acr-test-other");
    let path = dir.join("other_game.tlr");
    let header = Header::test(&[], &[("game", "lmu"), ("layout", "acc-1.8")]);
    Writer::new(BufWriter::new(File::create(&path).unwrap()), &header, 1)
        .unwrap()
        .finish(&[])
        .unwrap();
    let err = tl_acr::analysis::DECODER.open(&path, &[]).err().unwrap();
    assert!(format!("{err:#}").contains("unsupported recording"));
    std::fs::remove_dir_all(&dir).ok();
}
