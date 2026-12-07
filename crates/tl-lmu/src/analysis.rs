//! Reading LMU recordings into the game-neutral [`Recording`] model:
//! telemetry channels, car positions and laps.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use core::mem::{offset_of, size_of};
use tl_analysis::{
    Channel, ChannelSource, Columns, CommonChannel, GameDecoder, Recording, RecordingSummary, Run,
    Scanned, open_checked, page_id, scan_pages,
};
use tl_format::{Header, Reader};

use crate::channels::telemetry_channels;
use crate::classes::{self, class_from_car, normalise_class};
use crate::laps::{ScoringSample, TelemSample, split_laps};
use crate::layout::{Scoring, ScoringFrame, Telemetry, Vec3, VehicleScoring};
use crate::{GAME_ID, LAYOUT, SCORING_PAGE, TELEMETRY_PAGE, cstr};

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

    /// Reads the telemetry and scoring pages for lap splitting only: no
    /// positions and no channel columns.
    fn summarize(&self, path: &Path) -> Result<RecordingSummary> {
        summarize(path)
    }

    fn car_classes(&self) -> &'static [&'static str] {
        classes::CLASSES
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
    frame
        .get(offset..offset + 8)
        .and_then(|b| b.try_into().ok())
        .map_or(0.0, f64::from_le_bytes)
}

fn read_i32(frame: &[u8], offset: usize) -> i32 {
    frame
        .get(offset..offset + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, i32::from_le_bytes)
}

/// The player's class text of one scoring frame (empty when missing).
fn read_class(frame: &[u8]) -> String {
    let start = size_of::<Scoring>() + offset_of!(VehicleScoring, vehicle_class);
    let len = size_of::<[u8; 32]>();
    frame.get(start..start + len).map(cstr).unwrap_or_default()
}

/// What lap splitting needs from a recording, plus the class text.
struct Samples {
    telem: Vec<TelemSample>,
    scoring: Vec<ScoringSample>,
    /// First non-empty `vehicle_class` of the scoring frames.
    class_text: Option<String>,
    scanned: Scanned,
}

/// Reads the telemetry and scoring pages. `on_telem` sees every telemetry
/// frame as well, for what only `open` needs (positions).
fn collect_samples(
    r: &mut Reader<std::io::BufReader<std::fs::File>>,
    header: &Header,
    channels: &[Channel],
    preload: &[String],
    mut on_telem: impl FnMut(&[u8]),
) -> Result<Samples> {
    let telem_id = page_id(header, TELEMETRY_PAGE, size_of::<Telemetry>())?;
    let scoring_id = page_id(header, SCORING_PAGE, size_of::<ScoringFrame>())?;

    let (et_o, lap_o, start_o) = (
        offset_of!(Telemetry, elapsed_time),
        offset_of!(Telemetry, lap_number),
        offset_of!(Telemetry, lap_start_et),
    );
    let player_dist_o = size_of::<Scoring>() + offset_of!(VehicleScoring, lap_dist);
    let track_len_o = offset_of!(Scoring, lap_dist);

    let mut telem = Vec::new();
    let mut scoring = Vec::new();
    let mut class_text = None;
    let scanned = scan_pages(
        r,
        channels,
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
                    on_telem(f);
                }
            } else if page == scoring_id {
                for (ts, f) in frames.iter() {
                    scoring.push(ScoringSample {
                        t: header.seconds(ts),
                        lap_dist: read_f64(f, player_dist_o),
                        track_length: read_f64(f, track_len_o),
                    });
                    if class_text.is_none() {
                        class_text = Some(read_class(f)).filter(|c| !c.is_empty());
                    }
                }
            }
        },
    )?;
    Ok(Samples {
        telem,
        scoring,
        class_text,
        scanned,
    })
}

fn open(path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
    let mut r = open_checked(path, GAME_ID, LAYOUT)?;
    let header = r.header().clone();
    let telem_id = page_id(&header, TELEMETRY_PAGE, size_of::<Telemetry>())?;
    let channels = telemetry_channels();
    let pos_o = offset_of!(Telemetry, pos);

    let mut positions = Vec::new();
    let samples = collect_samples(&mut r, &header, &channels, preload, |f| {
        positions.push(map_position(
            read_f64(f, pos_o),
            read_f64(f, pos_o + offset_of!(Vec3, z)),
        ));
    })?;
    let Samples {
        telem,
        scoring,
        scanned,
        ..
    } = samples;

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

/// Laps and class of a recording, without positions or channel columns.
/// Lap indices, times and finished flags are those of `open`.
fn summarize(path: &Path) -> Result<RecordingSummary> {
    let mut r = open_checked(path, GAME_ID, LAYOUT)?;
    let header = r.header().clone();
    let samples = collect_samples(&mut r, &header, &[], &[], |_| {})?;
    let laps = split_laps(&samples.telem, &samples.scoring);
    // Prefer the class the logger wrote, when it is one of ours.
    let class = header
        .meta(tl_format::meta::CLASS)
        .and_then(|c| classes::CLASSES.iter().copied().find(|k| *k == c))
        .or_else(|| samples.class_text.as_deref().and_then(normalise_class))
        .or_else(|| class_from_car(header.meta(tl_format::meta::CAR).unwrap_or("")))
        .map(str::to_string);
    Ok(RecordingSummary::from_runs(
        &header,
        laps.iter()
            .enumerate()
            .map(|(index, lap)| (index, lap.time as f32, lap.complete)),
        class,
    ))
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
