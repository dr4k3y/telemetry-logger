//! Trim synthetic ACR recordings with the ACR decoder: unfinished runs are
//! removed, finished runs and the static page stay, and a file with no
//! finished run is deleted.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use tl_acr::{Graphics, Page, Physics, Static};
use tl_analysis::{GameDecoder, Recording, TrimOutcome, trim_file};
use tl_format::{ChunkKind, Event, Header, PageInfo, Reader, Writer};
use zerocopy::{FromZeros, IntoBytes};

const FREQ: i64 = 1_000_000;
const START_QPC: i64 = 5_000_000;
/// Clock standing still at the end of a finished run (the detector needs 2 s).
const HOLD_S: f64 = 4.0;
/// Length of an unfinished run; its clock is still running at the end.
const UNFINISHED_S: f64 = 8.0;

/// Event kinds of `tl_capture::events`.
const PHASE: u16 = 2;
const RECORDING_START: u16 = 1;
const RECORDING_STOP: u16 = 3;

#[derive(Clone, Copy)]
enum Kind {
    /// The clock stops at this stage time while frames keep coming.
    Finished(f64),
    /// The clock is still running when the run ends.
    Unfinished,
}

impl Kind {
    fn len(self) -> f64 {
        match self {
            Kind::Finished(stage) => 1.0 + stage + HOLD_S,
            Kind::Unfinished => UNFINISHED_S,
        }
    }
}

/// Stage clock (s) and distance (m) `driving` seconds after the countdown.
/// A finished run stops the clock and drives a few metres more.
fn sample(kind: Kind, driving: f64) -> (f32, f32) {
    match kind {
        Kind::Finished(stage) => {
            let clock = driving.min(stage);
            let dist = 200.0 + 20.0 * clock + 3.0 * (driving - stage).max(0.0);
            (clock as f32, dist as f32)
        }
        Kind::Unfinished => (driving as f32, (200.0 + 20.0 * driving) as f32),
    }
}

fn set_clock(g: &mut Graphics, s: f32) {
    let text = format!("{:02}:{:06.3}", (s / 60.0) as u32, s % 60.0);
    for (dst, c) in g.current_time.iter_mut().zip(text.encode_utf16()) {
        *dst = c;
    }
}

fn at(t: f64) -> i64 {
    START_QPC + (t * FREQ as f64) as i64
}

fn static_frame() -> Vec<u8> {
    let mut s = Static::new_zeroed();
    s.number_of_sessions = 7;
    s.as_bytes().to_vec()
}

fn page_id(header: &Header, page: Page) -> u16 {
    header
        .pages
        .iter()
        .find(|p| p.name == page.name())
        .unwrap()
        .id
}

/// Writes a recording with one run per entry of `runs`, back to back. Per
/// run: a physics chunk (100 Hz), a graphics chunk (10 Hz) and a PHASE event
/// (data: the run index) three seconds in. The static page has one frame.
fn write_recording(path: &Path, runs: &[Kind]) {
    let header = Header {
        qpc_frequency: FREQ as u64,
        start_qpc: START_QPC,
        start_unix_ms: 0,
        pages: Page::ALL
            .iter()
            .enumerate()
            .map(|(i, p)| PageInfo {
                id: i as u16,
                name: p.name().into(),
                size: p.size() as u32,
            })
            .collect(),
        meta: vec![
            ("game".into(), "acr".into()),
            ("layout".into(), "acc-1.8".into()),
            ("car".into(), "Test Car".into()),
            ("track".into(), "Test Stage".into()),
        ],
    };
    let phys_id = page_id(&header, Page::Physics);
    let gfx_id = page_id(&header, Page::Graphics);
    let static_id = page_id(&header, Page::Static);
    let mut w = Writer::new(BufWriter::new(File::create(path).unwrap()), &header, 1).unwrap();

    w.write_frames(static_id, &[at(0.0)], &static_frame())
        .unwrap();
    let mut events = vec![Event {
        ts: at(0.0),
        kind: RECORDING_START,
        data: Vec::new(),
    }];
    let mut t0 = 0.0f64;
    for (run, &kind) in runs.iter().enumerate() {
        let n = (kind.len() * 100.0).round() as i32;
        let (mut pts, mut pdata, mut gts, mut gdata) = (vec![], vec![], vec![], vec![]);
        for i in 0..n {
            let t = t0 + f64::from(i) * 0.01;
            let driving = (t - t0 - 1.0).max(0.0);
            let mut p = Physics::new_zeroed();
            p.packet_id = i;
            p.speed_kmh = if driving > 0.0 { 72.0 } else { 0.0 };
            p.gear = 2 + run as i32;
            pts.push(at(t));
            pdata.extend_from_slice(p.as_bytes());
            if i % 10 == 0 {
                let (clock, dist) = sample(kind, driving);
                let mut g = Graphics::new_zeroed();
                g.packet_id = i / 10;
                set_clock(&mut g, clock);
                g.distance_traveled = dist;
                gts.push(at(t));
                gdata.extend_from_slice(g.as_bytes());
            }
        }
        w.write_frames(phys_id, &pts, &pdata).unwrap();
        w.write_frames(gfx_id, &gts, &gdata).unwrap();
        events.push(Event {
            ts: at(t0 + 3.0),
            kind: PHASE,
            data: vec![run as u8],
        });
        t0 += kind.len();
    }
    events.push(Event {
        ts: at(t0),
        kind: RECORDING_STOP,
        data: b"stop".to_vec(),
    });
    w.write_events(&events).unwrap();

    // Frame counts of the original file, as the logger writes them.
    let physics: i32 = runs.iter().map(|k| (k.len() * 100.0).round() as i32).sum();
    let graphics = physics / 10;
    let stats = [
        ("frames.physics", physics.to_string()),
        ("frames.graphics", graphics.to_string()),
        ("frames.static", "1".to_string()),
        ("dropped_frames", "0".to_string()),
    ]
    .map(|(k, v)| (k.to_string(), v));
    w.finish(&stats).unwrap();
}

fn fixture(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tl-acr-trim-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("rec.tlr")
}

fn cleanup(path: &Path) {
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// `rec.tlr` becomes `rec.tlr.tmp`.
fn tmp_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.tmp", path.display()))
}

fn open(path: &Path) -> Recording {
    tl_acr::analysis::DECODER.open(path, &[]).unwrap().0
}

fn end_stats(path: &Path) -> Vec<(String, String)> {
    let mut r = Reader::open_path(path).unwrap();
    let scan = r.scan().unwrap();
    let end = scan
        .chunks
        .iter()
        .find(|c| c.header.kind == ChunkKind::End)
        .unwrap();
    r.read_end_stats(end).unwrap()
}

fn stat<'a>(stats: &'a [(String, String)], key: &str) -> &'a str {
    stats
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap()
}

#[test]
fn removes_unfinished_run_and_keeps_the_rest() {
    let path = fixture("mixed");
    write_recording(
        &path,
        &[Kind::Finished(5.0), Kind::Unfinished, Kind::Finished(7.0)],
    );

    // The fixture must split into the runs the test is about.
    let before = open(&path);
    let flags: Vec<bool> = before.runs.iter().map(|r| r.finished).collect();
    assert_eq!(flags, [true, false, true]);
    let frames: Vec<usize> = before.runs.iter().map(|r| r.frames.len()).collect();
    assert_eq!(frames, [1000, 800, 1200]);
    assert!((before.runs[0].stage_time - 5.0).abs() < 0.01);
    assert!((before.runs[2].stage_time - 7.0).abs() < 0.01);

    assert_eq!(
        trim_file(&path, &tl_acr::analysis::DECODER, 1).unwrap(),
        TrimOutcome::Trimmed {
            kept: 2,
            removed: 1
        }
    );
    assert!(!tmp_of(&path).exists());

    let after = open(&path);
    assert_eq!(after.runs.len(), 2);
    assert!(after.runs.iter().all(|r| r.finished));
    assert!((after.runs[0].stage_time - before.runs[0].stage_time).abs() < 1e-6);
    assert!((after.runs[1].stage_time - before.runs[2].stage_time).abs() < 1e-6);
    assert_eq!(after.header.start_qpc, before.header.start_qpc);

    // Events: the start, the stop and the phase events inside kept runs.
    let kinds: Vec<u16> = after.events.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [RECORDING_START, PHASE, PHASE, RECORDING_STOP]);
    assert_eq!(after.events[1].data, [0u8]);
    assert_eq!(after.events[2].data, [2u8]);

    // The static page keeps its frame.
    let mut r = Reader::open_path(&path).unwrap();
    let static_id = page_id(r.header(), Page::Static);
    let scan = r.scan().unwrap();
    let mut statics = Vec::new();
    for c in scan
        .chunks
        .iter()
        .filter(|c| c.header.kind == ChunkKind::Frames && c.header.page == static_id)
    {
        statics.push(r.read_frames(c).unwrap());
    }
    assert_eq!(statics.len(), 1);
    assert_eq!(statics[0].timestamps, [at(0.0)]);
    assert_eq!(statics[0].data, static_frame());
    drop(r);

    let stats = end_stats(&path);
    assert_eq!(stat(&stats, "discarded_runs"), "1");
    assert_eq!(stat(&stats, "frames.physics"), "2200");
    assert_eq!(stat(&stats, "frames.graphics"), "220");
    assert_eq!(stat(&stats, "frames.static"), "1");
    assert_eq!(stat(&stats, "dropped_frames"), "0");

    // Nothing left to remove: a second trim leaves the file alone.
    let trimmed = std::fs::read(&path).unwrap();
    assert_eq!(
        trim_file(&path, &tl_acr::analysis::DECODER, 1).unwrap(),
        TrimOutcome::Unchanged
    );
    assert_eq!(std::fs::read(&path).unwrap(), trimmed);
    cleanup(&path);
}

#[test]
fn deletes_file_with_only_unfinished_runs() {
    let path = fixture("unfinished_only");
    write_recording(&path, &[Kind::Unfinished, Kind::Unfinished]);
    let before = open(&path);
    assert_eq!(before.runs.len(), 2);
    assert!(before.runs.iter().all(|r| !r.finished));

    assert_eq!(
        trim_file(&path, &tl_acr::analysis::DECODER, 1).unwrap(),
        TrimOutcome::Deleted
    );
    assert!(!path.exists());
    assert!(!tmp_of(&path).exists());
    cleanup(&path);
}

#[test]
fn all_finished_runs_leave_the_file_unchanged() {
    let path = fixture("all_finished");
    write_recording(&path, &[Kind::Finished(5.0), Kind::Finished(7.0)]);
    let before = std::fs::read(&path).unwrap();

    assert_eq!(
        trim_file(&path, &tl_acr::analysis::DECODER, 1).unwrap(),
        TrimOutcome::Unchanged
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    cleanup(&path);
}
