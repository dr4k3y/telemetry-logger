//! Helpers shared by the viewer's tests and the frame benchmark.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Event, Pos2, RawInput, Rect, Vec2};
use tl_analysis::{ChannelSource, Recording, Run};
use tl_format::Header;
use tl_games::{RecordingSummary, RunTime};

use crate::Viewer;
use crate::files::FileEntry;
use crate::summaries::Summary;

/// A run over `frames` with 1 s and 10 m per sample.
pub(crate) fn run(
    index: usize,
    frames: std::ops::Range<usize>,
    finished: bool,
    stage_time: f32,
) -> Run {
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

/// A recording of `runs` with `frames` frames and no channels.
pub(crate) fn recording(runs: Vec<Run>, frames: usize) -> Recording {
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

/// Input for one frame of a window of `size` at time `t` (s).
pub(crate) fn raw_input(size: Vec2, t: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        time: Some(t),
        predicted_dt: 1.0 / 60.0,
        events,
        ..Default::default()
    }
}

/// The events of a left click at `pos`, one list per frame: move there,
/// press, release. The click is seen in the last frame.
pub(crate) fn click_frames(pos: Pos2) -> [Vec<Event>; 3] {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    [
        vec![Event::PointerMoved(pos)],
        vec![button(true)],
        vec![button(false)],
    ]
}

/// Runs one frame of `f` in `ctx` with no window.
pub(crate) fn run_frame(
    ctx: &egui::Context,
    input: RawInput,
    f: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut out = ctx.run_ui(input, f);
    // No GPU here: texture changes (the font atlas) are dropped, not uploaded.
    out.textures_delta.clear();
    out
}

/// A context with the viewer's theme, as the app has it.
pub(crate) fn themed_context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    ctx
}

/// Runs `f` once in a headless 800×600 frame with the viewer's theme.
pub(crate) fn run_headless(f: impl FnMut(&mut egui::Ui)) {
    let ctx = themed_context();
    run_frame(&ctx, raw_input(Vec2::new(800.0, 600.0), 0.0, Vec::new()), f);
}

/// Draws a few frames of the whole viewer without a window, with its theme.
pub(crate) fn draw(viewer: &mut Viewer) {
    let ctx = themed_context();
    for i in 0..3 {
        let input = raw_input(Vec2::new(1400.0, 900.0), f64::from(i) / 60.0, Vec::new());
        run_frame(&ctx, input, |ui| viewer.draw(ui));
    }
}

/// A summary of `game` on `track` with the finished `times`, one run each.
/// `run_count` is the number of times; set it on the result for more runs.
pub(crate) fn summary(
    game: &str,
    track: &str,
    car: &str,
    class: Option<&str>,
    start_unix_ms: i64,
    times: &[f32],
) -> RecordingSummary {
    RecordingSummary {
        game: game.into(),
        car: car.into(),
        track: track.into(),
        class: class.map(str::to_string),
        start_unix_ms,
        run_count: times.len(),
        finished: times
            .iter()
            .enumerate()
            .map(|(index, &time)| RunTime { index, time })
            .collect(),
    }
}

/// The listed file `rec{n}.tlr`, 1 MB, started at `start_unix_ms`.
pub(crate) fn file_entry(
    n: usize,
    game: &str,
    track: &str,
    car: &str,
    start_unix_ms: i64,
) -> FileEntry {
    FileEntry {
        path: PathBuf::from(format!("rec{n}.tlr")),
        game: Some(game.into()),
        stage: tl_analysis::stage_key_of(game, track),
        track: track.into(),
        car: car.into(),
        start_unix_ms,
        size: 1_000_000,
        mtime_ms: start_unix_ms,
    }
}

/// Start of recording `n` in the seeded lists: one minute after the last.
pub(crate) fn start_of(n: usize) -> i64 {
    1_700_000_000_000 + n as i64 * 60_000
}

/// Lists `files` in `viewer`; the ones with a summary have it too.
pub(crate) fn list_files(viewer: &mut Viewer, files: Vec<(FileEntry, Option<Summary>)>) {
    for (file, summary) in files {
        if let Some(summary) = summary {
            viewer.summaries.insert(file.path.clone(), summary);
        }
        viewer.files.push(file);
    }
    viewer.summary_progress = (viewer.summaries.len(), viewer.files.len());
    viewer.summary_gen += 1;
}

/// A viewer with no recording open and six listed files: five with a
/// summary, one (Fiat) still waiting for it.
pub(crate) fn seeded_viewer() -> Viewer {
    let seeded = |n, game, track, car, times: &[f32]| {
        let start = start_of(n);
        let mut s = summary(game, track, car, None, start, times);
        s.run_count += 1;
        (file_entry(n, game, track, car, start), Some(Ok(s)))
    };
    let mut viewer = Viewer::for_bench(Vec::new(), Vec::new());
    let files = vec![
        seeded(0, "acr", "Monza", "Lancia", &[130.0, 125.5]),
        seeded(1, "acr", "Monza", "Lancia", &[126.0]),
        seeded(2, "acr", "Monza", "Audi", &[120.0]),
        seeded(3, "acr", "Imola", "Audi", &[90.0]),
        seeded(4, "lmu", "Monza", "Aston", &[100.0]),
        (file_entry(5, "acr", "Monza", "Fiat", start_of(5)), None),
    ];
    list_files(&mut viewer, files);
    viewer
}
