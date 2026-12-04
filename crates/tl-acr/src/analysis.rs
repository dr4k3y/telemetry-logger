//! Reading ACR recordings into the game-neutral [`Recording`] model: physics
//! channels, stage distance, car positions and runs split on restarts.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use tl_analysis::series::{interpolate, running_max};
use tl_analysis::{ChannelSource, Columns, GameDecoder, Recording, Run, column, frame_count};
use tl_format::{ChunkKind, ChunkRef, Reader};

use crate::runs::{GfxSample, parse_clock, split_runs};
use crate::{GAME_ID, Graphics, LAYOUT, Page, page_channels};

/// Gap in graphics samples over which distance is not interpolated.
const MAX_INTERP_GAP_S: f64 = 0.5;

/// Channels shown the first time an ACR recording is opened.
const DEFAULT_CHANNELS: &[&str] = &["speed_kmh", "rpms", "gear", "gas", "brake", "steer_angle"];

/// Decoder of ACR recordings (registered in `tl-games`).
pub struct AcrDecoder;

pub static DECODER: AcrDecoder = AcrDecoder;

impl GameDecoder for AcrDecoder {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn default_channels(&self) -> &'static [&'static str] {
        DEFAULT_CHANNELS
    }

    fn open(&self, path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
        open(path, preload)
    }
}

/// Map position `[east, north]` of a car position (game x, z). With game z
/// to the east and x to the north the map matches the real-world orientation,
/// checked against rally-maps.com for Greece Elatia - Zeli.
fn map_position(x: f32, z: f32) -> [f32; 2] {
    [z, x]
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
    let page_id = |page: Page| -> Result<u16> {
        let info = header
            .pages
            .iter()
            .find(|p| p.name == page.name())
            .with_context(|| format!("no {} page in the recording", page.name()))?;
        if info.size as usize != page.size() {
            bail!(
                "{} page has {} bytes, expected {}",
                page.name(),
                info.size,
                page.size()
            );
        }
        Ok(info.id)
    };
    let (phys_id, gfx_id) = (page_id(Page::Physics)?, page_id(Page::Graphics)?);

    let channels = page_channels(Page::Physics);
    let wanted: Vec<usize> = preload
        .iter()
        .filter_map(|n| channels.iter().position(|c| &c.name == n))
        .collect();

    let scan = r.scan()?;
    // Capacity of everything with one value per channel-page frame.
    let page_chunks: Vec<ChunkRef> = scan
        .chunks
        .iter()
        .filter(|c| c.header.kind == ChunkKind::Frames && c.header.page == phys_id)
        .copied()
        .collect();
    let n_frames = frame_count(&page_chunks);
    let mut preloaded: Vec<Vec<f32>> = wanted.iter().map(|_| column(n_frames)).collect();
    let mut phys_chunks = Vec::new();
    let mut frame_t: Vec<f64> = Vec::new();
    let _ = frame_t.try_reserve_exact(n_frames);
    let mut gfx = Vec::new();
    let mut positions = Vec::new();
    let mut events = Vec::new();

    let gfx_channels = page_channels(Page::Graphics);
    let gfx_ch = |name: &str| {
        gfx_channels
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .with_context(|| format!("graphics channel {name} missing"))
    };
    let (dist_ch, x_ch, z_ch) = (
        gfx_ch("distance_traveled")?,
        gfx_ch("car_coordinates x")?,
        gfx_ch("car_coordinates z")?,
    );
    let clock = core::mem::offset_of!(Graphics, current_time);
    let clock_len = size_of::<[u16; 15]>();

    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames if c.header.page == phys_id => {
                let frames = r.read_frames(c)?;
                frame_t.extend(frames.timestamps.iter().map(|&ts| header.seconds(ts)));
                for (&ci, v) in wanted.iter().zip(&mut preloaded) {
                    let ch = &channels[ci];
                    v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
                }
                phys_chunks.push(*c);
            }
            ChunkKind::Frames if c.header.page == gfx_id => {
                let frames = r.read_frames(c)?;
                for (ts, f) in frames.iter() {
                    let units: Vec<u16> = f[clock..clock + clock_len]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .collect();
                    gfx.push(GfxSample {
                        t: header.seconds(ts),
                        clock: parse_clock(&crate::wstr(&units)),
                        dist: dist_ch.value(f),
                    });
                    positions.push(map_position(x_ch.value(f), z_ch.value(f)));
                }
            }
            ChunkKind::Events => events.extend(r.read_events(c)?),
            _ => {}
        }
    }

    let pos_t: Vec<f64> = gfx.iter().map(|g| g.t).collect();
    let gfx_dist: Vec<f32> = gfx.iter().map(|g| g.dist).collect();
    let distance = interpolate(&pos_t, &gfx_dist, &frame_t, MAX_INTERP_GAP_S);

    let spans = split_runs(&gfx);
    let mut runs: Vec<Run> = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let start = if i == 0 { 0.0 } else { gfx[s.gfx.start].t };
        let end = spans
            .get(i + 1)
            .map_or(f64::INFINITY, |n| gfx[n.gfx.start].t);
        let frames = frame_t.partition_point(|&t| t < start)..frame_t.partition_point(|&t| t < end);
        let zero = s.clock_zero.unwrap_or(start);
        let x_time: Arc<[f64]> = frame_t[frames.clone()].iter().map(|t| t - zero).collect();
        let x_dist: Arc<[f64]> = running_max(
            distance[frames.clone()]
                .iter()
                .map(|&d| f64::from(d - s.dist0)),
        )
        .into();
        runs.push(Run {
            index: i,
            start,
            clock_zero: s.clock_zero,
            dist0: s.dist0,
            stage_time: s.stage_time,
            length: s.length,
            finished: s.finished,
            frames,
            pos: s.gfx.clone(),
            x_time,
            x_dist,
        });
    }

    let rec = Recording {
        path: path.to_path_buf(),
        header,
        channels,
        frame_t,
        pos_t,
        positions,
        runs,
        events,
        damaged_tail: scan.damaged_tail,
        source: ChannelSource::new(path.to_path_buf(), phys_id, phys_chunks),
    };
    Ok((rec, wanted.into_iter().zip(preloaded).collect()))
}
