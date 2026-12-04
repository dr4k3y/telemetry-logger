//! Open a synthetic LMU recording (an out lap, a full lap and a lap cut
//! short) through the LMU decoder and check laps, axes and channel loading.

use std::fs::File;
use std::io::BufWriter;

use tl_analysis::GameDecoder;
use tl_format::{Header, PageInfo, Writer};
use tl_lmu::layout::{ScoringFrame, Telemetry};
use zerocopy::{FromZeros, IntoBytes};

const FREQ: i64 = 1_000_000;
const TRACK: f64 = 1000.0;
const SPEED: f64 = 50.0;
const START: f64 = 400.0;

#[test]
fn opens_recording_and_splits_laps() {
    let dir = std::env::temp_dir().join(format!("tl-lmu-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rec.tlr");

    let header = Header {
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
            ("car".into(), "Test Car".into()),
            ("track".into(), "Test Circuit".into()),
        ],
    };
    let mut w = Writer::new(BufWriter::new(File::create(&path).unwrap()), &header, 1).unwrap();

    // 50 s at 50 m/s from 400 m past the line: telemetry 10 Hz, scoring 2 Hz.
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
            sts.push((t * FREQ as f64) as i64);
            sdata.extend_from_slice(s.as_bytes());
        }
    }
    w.write_frames(0, &tts, &tdata).unwrap();
    w.write_frames(1, &sts, &sdata).unwrap();
    w.finish(&[]).unwrap();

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
