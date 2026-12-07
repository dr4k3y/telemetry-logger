//! Headless frame benchmark of the viewer on a synthetic recording.
//!
//! Each frame is drawn into an egui context with no window and tessellated,
//! so the time is the CPU cost of one frame. Measure in a release build with
//! nothing else running:
//!
//! `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`
//!
//! `frame_bench_smoke` runs the same scenarios briefly and is part of
//! `cargo test`, so the benchmark keeps compiling and drawing.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Pos2, RawInput, Rect, Vec2};
use tl_analysis::{Channel, ChannelSource, Columns, Recording, Run, ValueKind};
use tl_format::Header;
use tl_games::{RecordingSummary, RunTime};

use crate::files::FileEntry;
use crate::leaderboard::{BoardChoice, CarFilter};
use crate::loading::Open;
use crate::recordings_panel::SideView;
use crate::{Viewer, XAxis};

/// Frame rate of the channel page (Hz).
const FRAME_HZ: f64 = 320.0;
/// Rate of the position samples (Hz).
const POS_HZ: f64 = 50.0;
/// Number of synthetic channels (all ticked in the benchmark).
const CHANNELS: usize = 6;
const GROUPS: [&str; CHANNELS] = ["g0", "g1", "g2", "g3", "g4", "g5"];

/// Deterministic noise in [-0.5, 0.5) for sample `i` of channel `k` (no rand crate).
fn noise(i: usize, k: usize) -> f32 {
    let mut h = (i as u64)
        .wrapping_mul(8)
        .wrapping_add(k as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (h >> 40) as f32 / (1u32 << 24) as f32 - 0.5
}

/// A recording of `runs` finished runs of `seconds` each, one after another.
/// Each run is a little faster than the one before, so the deltas differ, and
/// its path turns with the distance driven, so it has corners.
fn synthetic(runs: usize, seconds: f64) -> Open {
    let frames_per_run = (seconds * FRAME_HZ).round() as usize;
    let pos_per_run = (seconds * POS_HZ).round() as usize;
    let total = runs * frames_per_run;
    let dt = 1.0 / FRAME_HZ;
    let dt_pos = 1.0 / POS_HZ;

    let mut frame_t = Vec::with_capacity(total);
    let mut cols: Columns = (0..CHANNELS)
        .map(|k| (k, Vec::with_capacity(total)))
        .collect();
    let mut pos_t = Vec::with_capacity(runs * pos_per_run);
    let mut positions = Vec::with_capacity(runs * pos_per_run);
    let mut run_list = Vec::with_capacity(runs);

    for run in 0..runs {
        let scale = 1.0 + 0.01 * run as f64;
        let speed = |t: f64| (20.0 + 10.0 * (t / 7.0).sin()) * scale;
        let start = run as f64 * seconds;
        let first_frame = run * frames_per_run;

        let mut x_time = Vec::with_capacity(frames_per_run);
        let mut x_dist = Vec::with_capacity(frames_per_run);
        let mut dist = 0.0;
        for i in 0..frames_per_run {
            let t = i as f64 * dt;
            x_time.push(t);
            x_dist.push(dist);
            dist += speed(t) * dt;
            frame_t.push(start + t);
            for (k, col) in &mut cols {
                let value = ((start + t) * (*k + 1) as f64).sin() as f32;
                col.push(value + 0.01 * noise(first_frame + i, *k));
            }
        }

        // Heading turns with the distance driven, so the path has corners.
        let first_pos = positions.len();
        let mut p = [0.0f64; 2];
        for j in 0..pos_per_run {
            let t = j as f64 * dt_pos;
            let k = ((t * FRAME_HZ).round() as usize).min(frames_per_run - 1);
            let heading = 1.2 * (x_dist[k] / 150.0).sin();
            positions.push([p[0] as f32, p[1] as f32]);
            pos_t.push(start + t);
            let step = speed(t) * dt_pos;
            p[0] += step * heading.sin();
            p[1] += step * heading.cos();
        }

        run_list.push(Run {
            index: run,
            start,
            clock_zero: Some(start),
            dist0: 0.0,
            stage_time: seconds as f32,
            length: dist as f32,
            finished: true,
            frames: first_frame..first_frame + frames_per_run,
            pos: first_pos..first_pos + pos_per_run,
            x_time: Arc::from(x_time),
            x_dist: Arc::from(x_dist),
        });
    }

    let channels = (0..CHANNELS)
        .map(|k| Channel {
            page: "bench",
            group: GROUPS[k],
            name: format!("ch{k}"),
            offset: 4 * k,
            kind: ValueKind::F32,
            unit: "",
            scale: 1.0,
            add: 0.0,
        })
        .collect();
    let path = PathBuf::from("bench.tlr");
    let rec = Recording {
        source: ChannelSource::new(path.clone(), 0, Vec::new()),
        path,
        header: Header {
            qpc_frequency: 1,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: Vec::new(),
            meta: Vec::new(),
        },
        channels,
        frame_t,
        pos_t,
        positions,
        runs: run_list,
        events: Vec::new(),
        damaged_tail: None,
    };
    Open::new(rec, cols)
}

/// Lists `n` ACR recordings on 10 stages with 20 cars, each with three
/// finished runs, and shows the leaderboard of the first stage.
fn list_recordings(viewer: &mut Viewer, n: usize) {
    for i in 0..n {
        let track = format!("Stage {}", i % 10);
        let car = format!("Car {}", i % 20);
        let start = 1_700_000_000_000 + i as i64 * 600_000;
        let path = PathBuf::from(format!("rec{i}.tlr"));
        let summary = RecordingSummary {
            game: "acr".into(),
            car: car.clone(),
            track: track.clone(),
            class: Some("Rally2".into()),
            start_unix_ms: start,
            run_count: 4,
            finished: (0..3)
                .map(|index| RunTime {
                    index,
                    time: 200.0 + ((i * 7 + index * 3) % 50) as f32,
                })
                .collect(),
        };
        viewer.summaries.insert(path.clone(), Ok(summary));
        viewer.files.push(FileEntry {
            path,
            game: Some("acr".into()),
            stage: tl_analysis::stage_key_of("acr", &track),
            track,
            car,
            start_unix_ms: start,
            size: 50_000_000,
            mtime_ms: start,
        });
    }
    viewer.summary_progress = (n, n);
    viewer.summary_gen += 1;
    viewer.settings.board_game = Some("acr".into());
    viewer.settings.boards.insert(
        "acr".into(),
        BoardChoice {
            track: Some("Stage 0".into()),
            filter: CarFilter::All,
        },
    );
}

/// Draws one frame at time `t` (s), tessellates it, and returns the time taken.
fn frame(ctx: &egui::Context, viewer: &mut Viewer, t: f64, pointer: Option<Pos2>) -> Duration {
    frame_with(
        ctx,
        viewer,
        t,
        pointer.map(Event::PointerMoved).into_iter().collect(),
    )
}

/// Like [`frame`], with any input `events`.
fn frame_with(ctx: &egui::Context, viewer: &mut Viewer, t: f64, events: Vec<Event>) -> Duration {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 900.0))),
        time: Some(t),
        predicted_dt: 1.0 / 60.0,
        events,
        ..Default::default()
    };
    let start = Instant::now();
    let mut out = ctx.run_ui(input, |ui| viewer.draw(ui));
    // No GPU here: texture changes (the font atlas) are dropped, not uploaded.
    out.textures_delta.clear();
    let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
    let elapsed = start.elapsed();
    std::hint::black_box(meshes);
    elapsed
}

/// What a scenario shows and what the pointer and playhead do.
#[derive(Debug, Clone, Copy)]
struct Scenario {
    name: &'static str,
    axis: XAxis,
    /// Playback from the start of the run (time axis).
    playing: bool,
    /// Plot range set before the warm-up.
    zoom: Option<(f64, f64)>,
    /// The pointer moves 4 px per frame along [`HOVER_Y`], from x = 400.
    hover: bool,
    /// Recordings listed in the side panel, with their summaries.
    recordings: usize,
    /// List shown in the side panel.
    side: SideView,
}

/// Height of the pointer in the hover scenario: inside the first channel
/// plot (the time delta plot above it ends at about y = 193).
const HOVER_Y: f32 = 280.0;

const SCENARIOS: [Scenario; 5] = [
    Scenario {
        name: "hover_distance",
        axis: XAxis::Distance,
        playing: false,
        zoom: None,
        hover: true,
        recordings: 0,
        side: SideView::Sessions,
    },
    Scenario {
        name: "play_time_full",
        axis: XAxis::Time,
        playing: true,
        zoom: None,
        hover: false,
        recordings: 0,
        side: SideView::Sessions,
    },
    Scenario {
        name: "play_time_zoom",
        axis: XAxis::Time,
        playing: true,
        zoom: Some((0.0, 20.0)),
        hover: false,
        recordings: 0,
        side: SideView::Sessions,
    },
    Scenario {
        name: "sessions_500",
        axis: XAxis::Distance,
        playing: false,
        zoom: None,
        hover: false,
        recordings: 500,
        side: SideView::Sessions,
    },
    Scenario {
        name: "leaderboard_500",
        axis: XAxis::Distance,
        playing: false,
        zoom: None,
        hover: false,
        recordings: 500,
        side: SideView::Leaderboard,
    },
];

/// Size of a benchmark: recording and number of frames.
struct Size {
    runs: usize,
    seconds: f64,
    warm_up: usize,
    measured: usize,
}

/// The size of the real benchmark: 4 runs of 4 minutes.
const FULL: Size = Size {
    runs: 4,
    seconds: 240.0,
    warm_up: 10,
    measured: 120,
};

/// A quick run for `cargo test`.
const SMOKE: Size = Size {
    runs: 1,
    seconds: 20.0,
    warm_up: 1,
    measured: 3,
};

/// Frame times in milliseconds of one scenario.
#[derive(Debug)]
struct Stats {
    mean_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    frames: usize,
}

/// Mean, 95th percentile (nearest rank) and maximum of `times` (ms, not empty).
fn stats(mut times: Vec<f64>) -> Stats {
    times.sort_by(f64::total_cmp);
    let n = times.len();
    Stats {
        mean_ms: times.iter().sum::<f64>() / n as f64,
        p95_ms: times[(n * 95).div_ceil(100) - 1],
        max_ms: times[n - 1],
        frames: n,
    }
}

/// Runs `scenario` on a fresh viewer and context. Returns the frame times
/// after the warm-up, and the viewer.
fn run_scenario(scenario: Scenario, size: &Size) -> (Stats, Viewer) {
    let channels = (0..CHANNELS).map(|k| format!("ch{k}")).collect();
    let open = synthetic(size.runs, size.seconds);
    let mut viewer = Viewer::for_bench(vec![open], channels);
    viewer.settings.show_map = true;
    viewer.settings.axis = scenario.axis;
    viewer.zoom_to = scenario.zoom;
    if scenario.playing {
        viewer.playback.playing = true;
        viewer.playback.x = Some(0.0);
    }
    viewer.settings.side_view = scenario.side;
    list_recordings(&mut viewer, scenario.recordings);

    let ctx = egui::Context::default();
    let mut t = 0.0;
    let mut times = Vec::with_capacity(size.measured);
    for i in 0..size.warm_up + size.measured {
        let pointer = scenario
            .hover
            .then(|| Pos2::new(400.0 + 4.0 * i as f32, HOVER_Y));
        let took = frame(&ctx, &mut viewer, t, pointer);
        if i >= size.warm_up {
            times.push(took.as_secs_f64() * 1000.0);
        }
        t += 1.0 / 60.0;
    }
    (stats(times), viewer)
}

#[test]
#[ignore = "benchmark: run in release, see the module docs"]
fn frame_bench() {
    for scenario in SCENARIOS {
        let (s, _) = run_scenario(scenario, &FULL);
        println!(
            "{}: mean {:.2} ms, p95 {:.2} ms, max {:.2} ms ({} frames)",
            scenario.name, s.mean_ms, s.p95_ms, s.max_ms, s.frames
        );
    }
}

#[test]
fn frame_bench_smoke() {
    for scenario in SCENARIOS {
        let (s, viewer) = run_scenario(scenario, &SMOKE);
        assert_eq!(s.frames, SMOKE.measured, "{}", scenario.name);
        // The plots were drawn: they set the visible range.
        assert!(viewer.view_x.is_some(), "{}", scenario.name);
        if scenario.hover {
            // The pointer is over a plot, so the cursor follows it.
            assert!(viewer.hover_x.is_some(), "{}", scenario.name);
        }
    }
}

#[test]
fn synthetic_recording_has_runs_and_corners() {
    let open = synthetic(2, 60.0);
    let rec = &open.rec;
    assert_eq!(rec.frame_t.len(), 2 * 60 * 320);
    assert_eq!(rec.runs[1].frames, 60 * 320..2 * 60 * 320);
    assert!(
        rec.runs
            .iter()
            .all(|r| r.finished && r.x_time.len() == 60 * 320)
    );
    assert!(rec.runs[0].x_dist.windows(2).all(|w| w[1] >= w[0]));
    assert!(open.data.values().all(|v| v.len() == rec.frame_t.len()));
    let corners = tl_analysis::run_corners(rec, &rec.runs[0]);
    assert!(corners.len() >= 2, "found {} corners", corners.len());
}

#[test]
fn plots_are_dragged_to_a_new_place_during_playback() {
    let channels: Vec<String> = (0..CHANNELS).map(|k| format!("ch{k}")).collect();
    let mut viewer = Viewer::for_bench(vec![synthetic(2, 20.0)], channels);
    viewer.settings.axis = XAxis::Time;
    viewer.playback.playing = true;
    viewer.playback.x = Some(0.0);
    let ctx = egui::Context::default();
    let mut t = 0.0;
    let mut step = |viewer: &mut Viewer, events: Vec<Event>| {
        frame_with(&ctx, viewer, t, events);
        t += 1.0 / 60.0;
    };
    for _ in 0..3 {
        step(&mut viewer, Vec::new());
    }
    let handle = |name: &str| -> Rect {
        ctx.data(|d| d.get_temp(crate::plots::handle_id(name)))
            .expect("handle drawn")
    };
    // The handles do not move the layout: each plot starts below the last.
    let gap = handle("ch1").top() - handle("ch0").top();
    assert!(gap >= crate::plots::PLOT_HEIGHT, "plots {gap} px apart");

    // Drag ch0 by its handle to low in the plot of ch2.
    let from = handle("ch0").center();
    let to = egui::pos2(from.x, handle("ch2").bottom() - 2.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    step(&mut viewer, vec![Event::PointerMoved(from)]);
    step(&mut viewer, vec![button(from, true)]);
    for i in 1..=10 {
        let p = from + (to - from) * (i as f32 / 10.0);
        step(&mut viewer, vec![Event::PointerMoved(p)]);
    }
    assert_eq!(viewer.plot_drag.as_deref(), Some("ch0"));
    step(&mut viewer, vec![button(to, false)]);
    step(&mut viewer, Vec::new());
    assert_eq!(viewer.plot_drag, None);
    assert_eq!(viewer.channels[..3], ["ch1", "ch2", "ch0"]);
    // Still playing from the start: the drag did not move the playhead.
    assert!(viewer.playback.playing);
    let x = viewer.playback.x.unwrap();
    assert!(x > 0.0 && x < 0.5, "playhead at {x}");
}
