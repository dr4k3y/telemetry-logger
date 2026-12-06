//! Reading LMU recordings into the game-neutral [`Recording`] model:
//! telemetry channels, car positions and laps.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use core::mem::{offset_of, size_of};
use tl_analysis::{
    Channel, ChannelSource, Columns, CommonChannel, GameDecoder, Recording, Run, open_checked,
    page_id, scan_pages,
};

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

    fn live_channels(&self) -> Vec<Channel> {
        telemetry_channels()
    }

    /// Pedals and steering use the unfiltered inputs (what the driver does),
    /// not the filtered ones the game feeds to the car. Steering uses
    /// `steering_input` (-1..1, like ACR's `steer_angle`), not the percentage.
    fn common_channel(&self, c: CommonChannel) -> Option<&'static str> {
        Some(match c {
            CommonChannel::Speed => "speed_kmh",
            CommonChannel::Gear => "gear",
            CommonChannel::Rpm => "engine_rpm",
            CommonChannel::MaxRpm => "engine_max_rpm",
            CommonChannel::Throttle => "throttle",
            CommonChannel::Brake => "brake",
            CommonChannel::Clutch => "clutch",
            CommonChannel::Steering => "steering_input",
            CommonChannel::Fuel => "fuel",
            CommonChannel::WaterTemp => "engine_water_temp",
            CommonChannel::SteeringLock => "steering_wheel_range",
        })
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
    let mut r = open_checked(path, GAME_ID, LAYOUT)?;
    let header = r.header().clone();
    let telem_id = page_id(&header, TELEMETRY_PAGE, size_of::<Telemetry>())?;
    let scoring_id = page_id(&header, SCORING_PAGE, size_of::<ScoringFrame>())?;

    let channels = telemetry_channels();

    let (et_o, lap_o, start_o, pos_o) = (
        offset_of!(Telemetry, elapsed_time),
        offset_of!(Telemetry, lap_number),
        offset_of!(Telemetry, lap_start_et),
        offset_of!(Telemetry, pos),
    );
    let player_dist_o = size_of::<Scoring>() + offset_of!(VehicleScoring, lap_dist);
    let track_len_o = offset_of!(Scoring, lap_dist);

    let mut telem = Vec::new();
    let mut positions = Vec::new();
    let mut scoring = Vec::new();
    let scanned = scan_pages(
        &mut r,
        &channels,
        preload,
        telem_id,
        &[scoring_id],
        |page, header, frames| {
            if page == telem_id {
                for (ts, f) in frames.iter() {
                    telem.push(TelemSample {
                        t: header.seconds(ts),
                        et: read_f64(f, et_o),
                        lap: read_i32(f, lap_o),
                        lap_start_et: read_f64(f, start_o),
                    });
                    positions.push(map_position(
                        read_f64(f, pos_o),
                        read_f64(f, pos_o + offset_of!(Vec3, z)),
                    ));
                }
            } else if page == scoring_id {
                for (ts, f) in frames.iter() {
                    scoring.push(ScoringSample {
                        t: header.seconds(ts),
                        lap_dist: read_f64(f, player_dist_o),
                        track_length: read_f64(f, track_len_o),
                    });
                }
            }
        },
    )?;

    let frame_t = scanned.frame_t;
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
        events: scanned.events,
        damaged_tail: scanned.damaged_tail,
        source: ChannelSource::new(path.to_path_buf(), telem_id, scanned.chunks),
    };
    Ok((rec, scanned.preloaded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn live_channel_names_are_unique() {
        let live = LmuDecoder.live_channels();
        let names: HashSet<&str> = live.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), live.len());
    }

    #[test]
    fn common_channels_exist_with_matching_units() {
        let live = LmuDecoder.live_channels();
        for c in [
            CommonChannel::Speed,
            CommonChannel::Gear,
            CommonChannel::Rpm,
            CommonChannel::Throttle,
            CommonChannel::Brake,
        ] {
            assert!(LmuDecoder.common_channel(c).is_some(), "{c:?}");
        }
        for c in CommonChannel::ALL {
            let Some(name) = LmuDecoder.common_channel(c) else {
                continue;
            };
            let ch = live
                .iter()
                .find(|l| l.name == name)
                .unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(ch.unit, c.unit(), "{name}");
        }
    }
}
