//! Open a synthetic LMU recording (an out lap, a full lap and a lap cut
//! short) through the LMU decoder and check laps, axes and channel loading.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use tl_analysis::GameDecoder;
use tl_format::{Header, PageInfo, Writer};
use tl_lmu::layout::{ScoringFrame, Telemetry};
use zerocopy::{FromZeros, IntoBytes};

const FREQ: i64 = 1_000_000;
const TRACK: f64 = 1000.0;
const SPEED: f64 = 50.0;
const START: f64 = 400.0;

/// Writes the synthetic recording of the tests: 50 s at 50 m/s from 400 m
/// past the line (an out lap, a full lap and a lap cut short).
fn write_recording(path: &Path, car: &str, class: &str) {
    write_recording_with(path, car, class, &[]);
}

/// As `write_recording`, with extra header entries.
fn write_recording_with(path: &Path, car: &str, class: &str, extra: &[(&str, &str)]) {
    let mut header = Header {
        qpc_frequency: FREQ as u64,
        start_qpc: 0,
        start_unix_ms: 0,
        pages: vec![
            PageInfo {
                id: 0,
                name: "telemetry".into(),
                size: size_of::<Telemetry>() as u32,
            },
            PageInfo {
                id: 1,
                name: "scoring".into(),
                size: size_of::<ScoringFrame>() as u32,
            },
        ],
        meta: vec![
            ("game".into(), "lmu".into()),
            ("layout".into(), "lmu-sm-1".into()),
            ("car".into(), car.into()),
            ("track".into(), "Test Circuit".into()),
        ],
    };
    for (k, v) in extra {
        header.meta.push((k.to_string(), v.to_string()));
    }
    let mut w = Writer::new(BufWriter::new(File::create(path).unwrap()), &header, 1).unwrap();

    // Telemetry 10 Hz, scoring 2 Hz.
    let (mut tts, mut tdata, mut sts, mut sdata) = (vec![], vec![], vec![], vec![]);
    for i in 0..=500 {
        let t = f64::from(i) * 0.1;
        let driven = START + SPEED * t;
        let lap = (driven / TRACK).floor() as i32;
        let lap_start = if lap == 0 {
            100.0
        } else {
            100.0 + (f64::from(lap) * TRACK - START) / SPEED
        };
        let mut tel = Telemetry::new_zeroed();
        tel.elapsed_time = 100.0 + t;
        tel.lap_number = lap;
        tel.lap_start_et = lap_start;
        tel.local_vel.z = -SPEED;
        tel.gear = 3;
        tel.pos.x = driven % TRACK;
        tts.push((t * FREQ as f64) as i64);
        tdata.extend_from_slice(tel.as_bytes());
        if i % 5 == 0 {
            let mut s = ScoringFrame::new_zeroed();
            s.info.lap_dist = TRACK;
            s.player.lap_dist = driven % TRACK;
            s.player.vehicle_class[..class.len()].copy_from_slice(class.as_bytes());
            sts.push((t * FREQ as f64) as i64);
            sdata.extend_from_slice(s.as_bytes());
        }
    }
    w.write_frames(0, &tts, &tdata).unwrap();
    w.write_frames(1, &sts, &sdata).unwrap();
    w.finish(&[]).unwrap();
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tl-lmu-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn opens_recording_and_splits_laps() {
    let dir = temp_dir("test");
    let path = dir.join("rec.tlr");
    write_recording(&path, "Test Car", "");

    let (rec, pre) = tl_lmu::analysis::DECODER
        .open(&path, &["speed_kmh".into(), "no_such_channel".into()])
        .unwrap();
    assert_eq!(rec.game(), "lmu");
    assert_eq!(rec.stage().as_deref(), Some("lmu: Test Circuit"));
    assert_eq!(rec.frame_t.len(), 501);
    assert_eq!(rec.positions.len(), 501);
    assert_eq!(pre.len(), 1, "unknown names are skipped");
    let (speed_i, speed) = &pre[0];
    assert_eq!(*speed_i, rec.channel_index("speed_kmh").unwrap());
    assert!(speed.iter().all(|&v| (v - 180.0).abs() < 1e-3));

    assert_eq!(rec.runs.len(), 3);
    let (out, full, last) = (&rec.runs[0], &rec.runs[1], &rec.runs[2]);
    assert!(!out.finished, "out lap");
    assert!(full.finished);
    assert!((full.stage_time - 20.0).abs() < 1e-3);
    assert!(full.x_dist[0] < 10.0 && *full.x_dist.last().unwrap() > 990.0);
    assert!(full.x_dist.windows(2).all(|w| w[0] <= w[1]));
    assert!(!last.finished, "recording ends during the lap");
    assert_eq!(out.frames.start, 0);
    assert_eq!(last.frames.end, 501);

    // Lazy loading gives the same values as the preload.
    let gear = rec.channels[rec.channel_index("gear").unwrap()].clone();
    let speed_ch = rec.channels[*speed_i].clone();
    let loaded = rec.source.load(&[gear, speed_ch]).unwrap();
    assert!(loaded[0].iter().all(|&g| g == 3.0));
    assert_eq!(&loaded[1], speed);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rejects_other_games_and_layouts() {
    let dir = std::env::temp_dir().join(format!("tl-lmu-test-other-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("other.tlr");
    let header = Header {
        qpc_frequency: 1,
        start_qpc: 0,
        start_unix_ms: 0,
        pages: Vec::new(),
        meta: vec![
            ("game".into(), "lmu".into()),
            ("layout".into(), "lmu-sm-0".into()),
        ],
    };
    Writer::new(File::create(&path).unwrap(), &header, 1)
        .unwrap()
        .finish(&[])
        .unwrap();
    let err = tl_lmu::analysis::DECODER.open(&path, &[]).err().unwrap();
    assert!(format!("{err:#}").contains("unsupported recording"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn summary_matches_open_and_reads_class_from_scoring() {
    let dir = temp_dir("summary");
    let path = dir.join("rec.tlr");
    write_recording(&path, "Test Car", "GT3");

    let (rec, _) = tl_lmu::analysis::DECODER.open(&path, &[]).unwrap();
    let summary = tl_lmu::analysis::DECODER.summarize(&path).unwrap();
    assert_eq!(summary.run_count, rec.runs.len());
    let expected: Vec<(usize, f32)> = rec
        .runs
        .iter()
        .filter(|r| r.finished)
        .map(|r| (r.index, r.stage_time))
        .collect();
    let got: Vec<(usize, f32)> = summary.finished.iter().map(|r| (r.index, r.time)).collect();
    assert_eq!(got, expected);
    assert_eq!(got.len(), 1);
    assert_eq!(summary.class.as_deref(), Some("LMGT3"));
    assert_eq!(summary.car, "Test Car");
    assert_eq!(summary.track, "Test Circuit");
    assert_eq!(summary.stage(), rec.stage());
    assert_eq!(
        tl_lmu::analysis::DECODER.car_classes(),
        tl_lmu::classes::CLASSES
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn summary_class_falls_back_to_the_car_name() {
    let dir = temp_dir("summary-car");
    let path = dir.join("rec.tlr");
    write_recording(&path, "X LMP2", "");
    let summary = tl_lmu::analysis::DECODER.summarize(&path).unwrap();
    assert_eq!(summary.class.as_deref(), Some("LMP2"));

    write_recording(&path, "Plain Car", "");
    let summary = tl_lmu::analysis::DECODER.summarize(&path).unwrap();
    assert_eq!(summary.class, None);

    // An unknown class text falls back to the car name too.
    write_recording(&path, "X LMP3", "Weird");
    let summary = tl_lmu::analysis::DECODER.summarize(&path).unwrap();
    assert_eq!(summary.class.as_deref(), Some("LMP3"));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn summary_prefers_the_header_class() {
    let dir = temp_dir("summary-header");
    let path = dir.join("rec.tlr");
    let class_of = |car: &str, text: &str, extra: &[(&str, &str)]| {
        write_recording_with(&path, car, text, extra);
        tl_lmu::analysis::DECODER.summarize(&path).unwrap().class
    };
    let hc = [("class", "Hypercar")];
    assert_eq!(class_of("X LMP2", "LMP2", &hc).as_deref(), Some("Hypercar"));
    assert_eq!(class_of("Plain Car", "", &hc).as_deref(), Some("Hypercar"));
    // An invalid header class falls back to the frames.
    let bad = [("class", "Nonsense")];
    assert_eq!(
        class_of("Plain Car", "LMGT3", &bad).as_deref(),
        Some("LMGT3")
    );
    std::fs::remove_dir_all(&dir).ok();
}
