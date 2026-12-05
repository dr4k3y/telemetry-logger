//! Reading LMU recordings into the game-neutral [`Recording`] model:
//! telemetry channels, car positions and laps.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use core::mem::{offset_of, size_of};
use tl_analysis::{ChannelSource, Columns, GameDecoder, Recording, Run, column, frame_count};
use tl_format::{ChunkKind, ChunkRef, Reader};

use crate::channels::telemetry_channels;
use crate::laps::{ScoringSample, TelemSample, split_laps};
use crate::layout::{Scoring, ScoringFrame, Telemetry, Vec3, VehicleScoring};
use crate::{GAME_ID, LAYOUT, SCORING_PAGE, TELEMETRY_PAGE};

/// Channels shown the first time an LMU recording is opened.
const DEFAULT_CHANNELS: &[&str] = &[
    "speed_kmh",
    "engine_rpm",
    "gear",
    "throttle",
    "brake",
    "steering",
];

/// Decoder of LMU recordings (registered in `tl-games`).
pub struct LmuDecoder;

pub static DECODER: LmuDecoder = LmuDecoder;

impl GameDecoder for LmuDecoder {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn default_channels(&self) -> &'static [&'static str] {
        DEFAULT_CHANNELS
    }

    fn run_noun(&self) -> &'static str {
        "Lap"
    }

    fn open(&self, path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
        open(path, preload)
    }
}

/// Map position `[east, north]` of a world position. The world frame is
/// left-handed with +y up, so seen from above x and z form a non-mirrored
/// map. Whether +z is really north depends on the track's model.
fn map_position(x: f64, z: f64) -> [f32; 2] {
    [x as f32, z as f32]
}

fn read_f64(frame: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(frame[offset..offset + 8].try_into().expect("8 bytes"))
}

fn read_i32(frame: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(frame[offset..offset + 4].try_into().expect("4 bytes"))
}

fn open(path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
    let mut r =
        Reader::open_path(path).with_context(|| format!("cannot open {}", path.display()))?;
    let header = r.header().clone();
    match (
        header.meta(tl_format::meta::GAME),
        header.meta(tl_format::meta::LAYOUT),
    ) {
        (Some(GAME_ID), Some(LAYOUT)) => {}
        (game, layout) => bail!(
            "unsupported recording (game {}, layout {})",
            game.unwrap_or("?"),
            layout.unwrap_or("?")
        ),
    }
    let page_id = |name: &str, size: usize| -> Result<u16> {
        let info = header
            .pages
            .iter()
            .find(|p| p.name == name)
            .with_context(|| format!("no {name} page in the recording"))?;
        if info.size as usize != size {
            bail!("{name} page has {} bytes, expected {size}", info.size);
        }
        Ok(info.id)
    };
    let telem_id = page_id(TELEMETRY_PAGE, size_of::<Telemetry>())?;
    let scoring_id = page_id(SCORING_PAGE, size_of::<ScoringFrame>())?;

    let channels = telemetry_channels();
    let wanted: Vec<usize> = preload
        .iter()
        .filter_map(|n| channels.iter().position(|c| &c.name == n))
        .collect();

    let (et_o, lap_o, start_o, pos_o) = (
        offset_of!(Telemetry, elapsed_time),
        offset_of!(Telemetry, lap_number),
        offset_of!(Telemetry, lap_start_et),
        offset_of!(Telemetry, pos),
    );
    let player_dist_o = size_of::<Scoring>() + offset_of!(VehicleScoring, lap_dist);
    let track_len_o = offset_of!(Scoring, lap_dist);

    let scan = r.scan()?;
    // Capacity of everything with one value per channel-page frame.
    let page_chunks: Vec<ChunkRef> = scan
        .chunks
        .iter()
        .filter(|c| c.header.kind == ChunkKind::Frames && c.header.page == telem_id)
        .copied()
        .collect();
    let n_frames = frame_count(&page_chunks);
    let mut preloaded: Vec<Vec<f32>> = wanted.iter().map(|_| column(n_frames)).collect();
    let mut chunks = Vec::new();
    let mut frame_t: Vec<f64> = column(n_frames);
    let mut telem = Vec::new();
    let mut positions = Vec::new();
    let mut scoring = Vec::new();
    let mut events = Vec::new();
    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames if c.header.page == telem_id => {
                let frames = r.read_frames(c)?;
                for (ts, f) in frames.iter() {
                    let t = header.seconds(ts);
                    frame_t.push(t);
                    telem.push(TelemSample {
                        t,
                        et: read_f64(f, et_o),
                        lap: read_i32(f, lap_o),
                        lap_start_et: read_f64(f, start_o),
                    });
                    positions.push(map_position(
                        read_f64(f, pos_o),
                        read_f64(f, pos_o + offset_of!(Vec3, z)),
                    ));
                }
                for (&ci, v) in wanted.iter().zip(&mut preloaded) {
                    let ch = &channels[ci];
                    v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
                }
                chunks.push(*c);
            }
            ChunkKind::Frames if c.header.page == scoring_id => {
                let frames = r.read_frames(c)?;
                for (ts, f) in frames.iter() {
                    scoring.push(ScoringSample {
                        t: header.seconds(ts),
                        lap_dist: read_f64(f, player_dist_o),
                        track_length: read_f64(f, track_len_o),
                    });
                }
            }
            ChunkKind::Events => events.extend(r.read_events(c)?),
            _ => {}
        }
    }

    let runs = split_laps(&telem, &scoring)
        .into_iter()
        .enumerate()
        .map(|(index, lap)| Run {
            index,
            start: frame_t[lap.frames.start],
            clock_zero: Some(lap.clock_zero),
            dist0: 0.0,
            stage_time: lap.time as f32,
            length: lap.x_dist.last().copied().unwrap_or(0.0) as f32,
            finished: lap.complete,
            pos: lap.frames.clone(),
            frames: lap.frames,
            x_time: Arc::from(lap.x_time),
            x_dist: Arc::from(lap.x_dist),
        })
        .collect();

    let rec = Recording {
        path: path.to_path_buf(),
        header,
        channels,
        pos_t: frame_t.clone(),
        frame_t,
        positions,
        runs,
        events,
        damaged_tail: scan.damaged_tail,
        source: ChannelSource::new(path.to_path_buf(), telem_id, chunks),
    };
    Ok((rec, wanted.into_iter().zip(preloaded).collect()))
}
