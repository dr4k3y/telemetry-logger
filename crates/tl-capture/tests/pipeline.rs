//! The whole capture pipeline (sampler and writer threads) with a fake game:
//! a recording starts while "driving", ends in the menu or on shutdown, and
//! lands on disk as a complete `.tlr` file.
#![cfg(windows)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tl_capture::{
    Capture, CaptureConfig, CaptureState, GameSource, Observation, OutputConfig, PageDesc, Phase,
    Polling, StatusSnapshot,
};
use tl_format::{ChunkKind, Reader};

const PAGE_SIZE: usize = 16;
const PAGES: &[PageDesc] = &[PageDesc {
    id: 0,
    name: "fast",
    size: PAGE_SIZE,
    min_interval: Duration::ZERO,
    live_only: true,
}];

/// A game whose physics advances on every poll while `driving` is set.
struct FakeGame {
    driving: Arc<AtomicBool>,
    attached: bool,
    counter: i64,
}

impl GameSource for FakeGame {
    fn game_id(&self) -> &'static str {
        "fake"
    }
    fn pages(&self) -> &'static [PageDesc] {
        PAGES
    }
    fn attach(&mut self) -> io::Result<bool> {
        self.attached = true;
        Ok(true)
    }
    fn detach(&mut self) {
        self.attached = false;
    }
    fn is_attached(&self) -> bool {
        self.attached
    }
    fn alive(&mut self) -> bool {
        true
    }
    fn observe(&mut self, _now: i64) -> Observation {
        let driving = self.driving.load(Ordering::Relaxed);
        if driving {
            self.counter += 1;
        }
        Observation {
            phase: if driving { Phase::Live } else { Phase::Menu },
            physics_counter: self.counter,
            session_key: Some(7),
        }
    }
    fn read_if_changed(&mut self, _page: u16, buf: &mut [u8]) -> bool {
        buf.fill(0);
        buf[..8].copy_from_slice(&self.counter.to_le_bytes());
        true
    }
    fn reset_change_tracking(&mut self) {}
    fn session_meta(&mut self) -> Vec<(String, String)> {
        vec![
            ("game".into(), "fake".into()),
            ("car".into(), "Test Car".into()),
            ("track".into(), "Test: Stage".into()),
        ]
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tl-capture-pipeline-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn config(dir: &Path) -> CaptureConfig {
    CaptureConfig {
        polling: Polling {
            period: Duration::from_millis(1),
            after_step: Duration::from_millis(1),
        },
        idle_poll_period: Duration::from_millis(5),
        attach_interval: Duration::from_millis(10),
        flush_interval: Duration::from_millis(100),
        menu_grace: Duration::from_millis(100),
        output: OutputConfig {
            dir: dir.to_path_buf(),
            fallback_dir: dir.join("fallback"),
            min_free_bytes: 0,
            ..OutputConfig::default()
        },
        app_version: "test".into(),
        ..CaptureConfig::default()
    }
}

fn start(cfg: CaptureConfig) -> (Capture, Arc<AtomicBool>) {
    let driving = Arc::new(AtomicBool::new(true));
    let game = FakeGame {
        driving: driving.clone(),
        attached: false,
        counter: 0,
    };
    (Capture::start(game, cfg, None).unwrap(), driving)
}

fn wait_for(capture: &Capture, what: &str, ok: impl Fn(&StatusSnapshot) -> bool) -> StatusSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = capture.status();
        if ok(&s) {
            return s;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {s:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Frame count and End-chunk statistics of a finished recording.
fn read_back(
    path: &Path,
) -> (
    usize,
    Vec<(String, String)>,
    Reader<std::io::BufReader<std::fs::File>>,
) {
    assert_eq!(path.extension().unwrap(), "tlr");
    assert!(!path.with_extension("tlr.part").exists());
    let mut r = Reader::open_path(path).unwrap();
    let scan = r.scan().unwrap();
    assert!(scan.complete, "End chunk written");
    assert!(scan.damaged_tail.is_none());
    let mut frames = 0;
    let mut stats = Vec::new();
    let mut last_counter = 0;
    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames => {
                let f = r.read_frames(c).unwrap();
                for (_, frame) in f.iter() {
                    let counter = i64::from_le_bytes(frame[..8].try_into().unwrap());
                    assert!(counter > last_counter, "frames in order");
                    last_counter = counter;
                }
                frames += f.len();
            }
            ChunkKind::End => stats = r.read_end_stats(c).unwrap(),
            ChunkKind::Events => {}
        }
    }
    (frames, stats, r)
}

fn stat<'a>(stats: &'a [(String, String)], key: &str) -> &'a str {
    stats
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("no {key} in {stats:?}"))
}

#[test]
fn records_while_driving_and_stops_in_the_menu() {
    let dir = temp_dir("menu");
    let (capture, driving) = start(config(&dir));
    wait_for(&capture, "recording", |s| {
        s.state == CaptureState::Recording
    });
    std::thread::sleep(Duration::from_millis(300));
    driving.store(false, Ordering::Relaxed);
    let s = wait_for(&capture, "the saved file", |s| s.last_file.is_some());
    assert_eq!(s.state, CaptureState::Attached);
    let path = s.last_file.unwrap();
    assert!(
        path.starts_with(dir.join("FAKE")),
        "per-game subfolder: {path:?}"
    );
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with("_fake_Test_Car_Test_Stage.tlr"), "{name}");

    let (frames, stats, r) = read_back(&path);
    assert!(frames > 10, "{frames} frames");
    assert_eq!(stat(&stats, "frames.fast"), frames.to_string());
    assert_eq!(stat(&stats, "stop_reason"), "back to menu");
    assert_eq!(r.header().meta("app_version"), Some("test"));
    assert_eq!(capture.shutdown().state, CaptureState::Stopped);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn shutdown_finishes_the_recording() {
    let dir = temp_dir("shutdown");
    let (capture, _driving) = start(config(&dir));
    wait_for(&capture, "frames", |s| s.frames_written > 0);
    let s = capture.shutdown();
    let (frames, stats, _) = read_back(&s.last_file.expect("file saved on shutdown"));
    assert!(frames > 0);
    assert_eq!(stat(&stats, "stop_reason"), "shutdown");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disabling_auto_record_stops_the_recording() {
    let dir = temp_dir("disabled");
    let (capture, _driving) = start(config(&dir));
    wait_for(&capture, "recording", |s| {
        s.state == CaptureState::Recording
    });
    capture.set_auto_record(false);
    let s = wait_for(&capture, "the saved file", |s| s.last_file.is_some());
    let (_, stats, _) = read_back(&s.last_file.unwrap());
    assert_eq!(stat(&stats, "stop_reason"), "auto-recording disabled");
    drop(capture);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn record_rate_limits_frames() {
    let dir = temp_dir("rate");
    let cfg = CaptureConfig {
        record_rates: vec![("fast", 20)],
        ..config(&dir)
    };
    let (capture, _driving) = start(cfg);
    wait_for(&capture, "recording", |s| {
        s.state == CaptureState::Recording
    });
    std::thread::sleep(Duration::from_millis(1000));
    let s = capture.shutdown();
    let (frames, _, r) = read_back(&s.last_file.unwrap());
    // 20 per second, plus the first frame and timing slack.
    assert!(
        (5..=30).contains(&frames),
        "{frames} frames in ~1 s at 20 Hz"
    );
    assert_eq!(r.header().meta("record_rate_hz.fast"), Some("20"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unusable_folder_falls_back() {
    let dir = temp_dir("fallback");
    std::fs::create_dir_all(&dir).unwrap();
    let blocker = dir.join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let mut cfg = config(&dir);
    cfg.output.dir = blocker;
    let (capture, _driving) = start(cfg);
    let s = wait_for(&capture, "the warning", |s| s.warning.is_some());
    assert!(
        s.warning
            .as_deref()
            .is_some_and(|w| w.contains("output folder unavailable"))
    );
    let s = capture.shutdown();
    assert!(s.last_file.unwrap().starts_with(dir.join("fallback")));
    let _ = std::fs::remove_dir_all(dir);
}

/// Paths the after-finish hook was called with (shared by all tests; each
/// test filters by its own folder).
static HOOK_CALLS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn record_after_finish(path: &Path, _zstd_level: i32) {
    // Slow on purpose: shutdown must still wait for it.
    std::thread::sleep(Duration::from_millis(200));
    HOOK_CALLS.lock().unwrap().push(path.to_path_buf());
}

#[test]
fn after_finish_runs_on_the_saved_file_before_shutdown_returns() {
    let dir = temp_dir("after-finish");
    let cfg = CaptureConfig {
        after_finish: Some(record_after_finish),
        ..config(&dir)
    };
    let (capture, _driving) = start(cfg);
    wait_for(&capture, "frames", |s| s.frames_written > 0);
    let s = capture.shutdown();
    let path = s.last_file.expect("file saved on shutdown");
    assert_eq!(path.extension().unwrap(), "tlr");
    assert!(path.exists());
    assert!(!path.with_extension("tlr.part").exists());

    let calls: Vec<PathBuf> = HOOK_CALLS
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.starts_with(&dir))
        .cloned()
        .collect();
    assert_eq!(calls, vec![path]);
    let _ = std::fs::remove_dir_all(dir);
}
