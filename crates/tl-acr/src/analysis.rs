//! Reading ACR recordings into the game-neutral [`Recording`] model: physics
//! channels, stage distance, car positions and runs split on restarts.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use tl_analysis::series::{interpolate, running_max};
use tl_analysis::{
    Channel, ChannelSource, Columns, CommonChannel, GameDecoder, Preloader, Recording, Run,
    TrimPlan, check_game, page_id,
};
use tl_format::{ChunkKind, Reader};

use crate::runs::{GfxSample, parse_clock_units, split_runs};
use crate::{GAME_ID, Graphics, LAYOUT, Page, page_channels, utf16_units};

/// Channels of all three pages for live widgets. A name already used by an
/// earlier page gets the page name as a prefix (`graphics: name`), so names
/// are unique. Physics names are never changed (recordings use them).
fn live_channels() -> Vec<Channel> {
    let mut out: Vec<Channel> = Vec::new();
    for page in [Page::Physics, Page::Graphics, Page::Static] {
        for mut ch in page_channels(page) {
            if out.iter().any(|o| o.name == ch.name) {
                ch.name = format!("{}: {}", page.name(), ch.name);
            }
            out.push(ch);
        }
    }
    out
}

/// ACR channel (physics page, converted units) of a common channel.
fn common_channel(c: CommonChannel) -> Option<&'static str> {
    Some(match c {
        // Not published by ACR; a per-car table supplies it.
        CommonChannel::SteeringLock => return None,
        CommonChannel::Speed => "speed_kmh",
        CommonChannel::Gear => "gear",
        CommonChannel::Rpm => "rpms",
        CommonChannel::MaxRpm => "current_max_rpm",
        CommonChannel::Throttle => "gas",
        CommonChannel::Brake => "brake",
        CommonChannel::Clutch => "clutch",
        CommonChannel::Steering => "steer_angle",
        CommonChannel::Fuel => "fuel",
        CommonChannel::WaterTemp => "water_temp",
    })
}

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

    fn trims_runs(&self) -> bool {
        true
    }

    fn live_channels(&self) -> Vec<Channel> {
        live_channels()
    }

    fn common_channel(&self, c: CommonChannel) -> Option<&'static str> {
        common_channel(c)
    }

    /// Each finished run keeps its frames up to the next run's start. That
    /// keeps the frames after the finish line (the stopped clock is how a
    /// finish is detected) and drops the next run's restart sample.
    fn trim_plan(&self, rec: &Recording) -> Option<TrimPlan> {
        let keep = rec
            .runs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.finished)
            .map(|(i, r)| {
                let from = if i == 0 { f64::NEG_INFINITY } else { r.start };
                let to = rec.runs.get(i + 1).map_or(f64::INFINITY, |n| n.start);
                from..to
            })
            .collect();
        let filtered_pages = [Page::Physics, Page::Graphics]
            .iter()
            .filter_map(|p| page_id(&rec.header, p.name(), p.size()).ok())
            .collect();
        Some(TrimPlan {
            keep,
            filtered_pages,
        })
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
    check_game(&header, GAME_ID, LAYOUT)?;
    let phys_id = page_id(&header, Page::Physics.name(), Page::Physics.size())?;
    let gfx_id = page_id(&header, Page::Graphics.name(), Page::Graphics.size())?;

    let channels = page_channels(Page::Physics);
    let scan = r.scan()?;
    let mut preloader = Preloader::new(&channels, preload, phys_id, &scan.chunks);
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
                preloader.add(&channels, &header, c, &frames);
            }
            ChunkKind::Frames if c.header.page == gfx_id => {
                let frames = r.read_frames(c)?;
                for (ts, f) in frames.iter() {
                    gfx.push(GfxSample {
                        t: header.seconds(ts),
                        clock: parse_clock_units(utf16_units(&f[clock..clock + clock_len])),
                        dist: dist_ch.value(f),
                    });
                    positions.push(map_position(x_ch.value(f), z_ch.value(f)));
                }
            }
            ChunkKind::Events => events.extend(r.read_events(c)?),
            _ => {}
        }
    }

    let (frame_t, phys_chunks, preloaded) = preloader.finish();
    let pos_t: Vec<f64> = gfx.iter().map(|g| g.t).collect();
    let gfx_dist: Vec<f32> = gfx.iter().map(|g| g.dist).collect();
    let distance = interpolate(&pos_t, &gfx_dist, &frame_t, MAX_INTERP_GAP_S);
    let runs = build_runs(&gfx, &frame_t, &distance);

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
    Ok((rec, preloaded))
}

/// Runs split from the graphics samples, with their channel-page frames
/// and distance axis. `distance` has one value per entry of `frame_t`.
fn build_runs(gfx: &[GfxSample], frame_t: &[f64], distance: &[f32]) -> Vec<Run> {
    let spans = split_runs(gfx);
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
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn live_channel_names_are_unique_and_keep_physics_names() {
        let live = live_channels();
        let names: HashSet<&str> = live.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), live.len());
        let physics = page_channels(Page::Physics);
        assert!(physics.iter().zip(&live).all(|(p, l)| p.name == l.name));
        for page in [Page::Physics, Page::Graphics, Page::Static] {
            assert!(live.iter().any(|c| c.page == page.name()));
        }
    }

    #[test]
    fn common_channels_exist_with_matching_units() {
        let live = live_channels();
        for c in CommonChannel::ALL {
            if c == CommonChannel::SteeringLock {
                // ACR does not publish the steering lock.
                assert!(AcrDecoder.common_channel(c).is_none());
                continue;
            }
            let name = AcrDecoder
                .common_channel(c)
                .expect("ACR publishes every other common channel");
            let ch = live
                .iter()
                .find(|l| l.name == name)
                .unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(ch.unit, c.unit(), "{name}");
        }
    }
}
