//! [`LiveSource`] for Le Mans Ultimate: lap time from the player's telemetry,
//! distance from the scoring record, split into laps like the recording
//! decoder does ([`LapTracker`]).
//!
//! Scoring (and with it the distance along the track) is published at only
//! ~5 Hz, so between scoring updates the distance is extrapolated with the
//! car's speed. Reading stays passive, as in [`LmuSource`].

use std::io;

use core::mem::offset_of;
use tl_capture::{GameSource, Phase};
use tl_live::{Completed, LiveSource, LiveState, RunProgress};
use zerocopy::FromBytes;

use crate::laps::{LapTracker, TelemSample, Unwrapper};
use crate::layout::{
    SCORING_OFFSET, Scoring, Telemetry, Vec3, VehicleScoring, telemetry_offset,
    vehicle_scoring_offset,
};
use crate::source::{LmuSource, SCORING_ET, TELEM_ET, TELEM_ID};
use crate::{GAME_ID, cstr};

const TELEM_LAP: usize = offset_of!(Telemetry, lap_number);
const TELEM_LAP_START: usize = offset_of!(Telemetry, lap_start_et);
const TELEM_VEL: usize = offset_of!(Telemetry, local_vel);
const VS_LAP_DIST: usize = offset_of!(VehicleScoring, lap_dist);
const TRACK_LENGTH: usize = SCORING_OFFSET + offset_of!(Scoring, lap_dist);
/// Longest extrapolation past the last scoring update (s).
const MAX_EXTRAPOLATION_S: f64 = 0.5;

const _: () = assert!(
    TELEM_LAP.is_multiple_of(4)
        && TELEM_LAP_START.is_multiple_of(4)
        && TELEM_VEL.is_multiple_of(4)
        && VS_LAP_DIST.is_multiple_of(4)
        && TRACK_LENGTH.is_multiple_of(4)
);

pub struct LmuLive {
    /// Detection, game state and session identity are those of the capture source.
    source: LmuSource,
    /// Telemetry time of the last sample.
    last_et: Option<u64>,
    /// Scoring time of the last scoring update and the unwrapped distance then.
    scoring: Option<(f64, f64)>,
    unwrap: Unwrapper,
    tracker: LapTracker,
    run: Option<RunProgress>,
}

impl LmuLive {
    /// Live source for the real game (requires `Le Mans Ultimate.exe`).
    pub fn new() -> Self {
        Self::with(LmuSource::new())
    }

    /// Live source for the `tl-dev lmu-sim` simulator.
    pub fn simulated() -> Self {
        Self::with(LmuSource::simulated())
    }

    fn with(source: LmuSource) -> Self {
        Self {
            source,
            last_et: None,
            scoring: None,
            unwrap: Unwrapper::default(),
            tracker: LapTracker::new(),
            run: None,
        }
    }

    /// Sample the player's telemetry if it changed since the last poll.
    fn sample(&mut self, idx: usize) -> Option<Completed> {
        let off = telemetry_offset(idx);
        let map = self.source.map();
        let et_bits = map.read_u64(off + TELEM_ET);
        if self.last_et == Some(et_bits) {
            return None;
        }
        self.last_et = Some(et_bits);
        let f64_at = |o: usize| f64::from_bits(map.read_u64(o));
        let et = f64::from_bits(et_bits);
        let lap = map.read_i32(off + TELEM_LAP);
        let lap_start_et = f64_at(off + TELEM_LAP_START);
        let speed = [
            offset_of!(Vec3, x),
            offset_of!(Vec3, y),
            offset_of!(Vec3, z),
        ]
        .into_iter()
        .map(|part| f64_at(off + TELEM_VEL + part).powi(2))
        .sum::<f64>()
        .sqrt();
        let track_length = f64_at(TRACK_LENGTH);
        let scoring_et = f64_at(SCORING_ET);
        let telem_id = map.read_u32(off + TELEM_ID);

        // A new scoring update moves the distance on; until the next one it
        // is extrapolated with the speed.
        if self.scoring.is_none_or(|(t, _)| t != scoring_et)
            && let Some(slot) = self.source.find_player_slot(telem_id)
        {
            let lap_dist = f64::from_bits(
                self.source
                    .map()
                    .read_u64(vehicle_scoring_offset(slot) + VS_LAP_DIST),
            );
            self.scoring = Some((scoring_et, self.unwrap.push(lap_dist, track_length)));
        }
        let dist = self.scoring.map_or(f64::NAN, |(t, d)| {
            d + speed * (et - t).clamp(0.0, MAX_EXTRAPOLATION_S)
        });
        let step = self.tracker.push(
            TelemSample {
                t: et,
                et,
                lap,
                lap_start_et,
            },
            dist,
            track_length,
        );
        // The completed lap is the previous one.
        let completed = step.completed.map(|time| Completed {
            id: step.id - 1,
            time,
        });
        self.run = Some(RunProgress {
            id: step.id,
            time: Some(step.time).filter(|t| *t >= 0.0),
            dist: step.dist,
        });
        completed
    }
}

impl Default for LmuLive {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveSource for LmuLive {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn attach(&mut self) -> io::Result<bool> {
        let ok = self.source.attach()?;
        if ok {
            self.last_et = None;
            self.scoring = None;
            self.unwrap = Unwrapper::default();
        }
        Ok(ok)
    }

    fn detach(&mut self) {
        self.source.detach();
        self.run = None;
    }

    fn is_attached(&self) -> bool {
        self.source.is_attached()
    }

    fn alive(&mut self) -> bool {
        self.source.alive()
    }

    fn poll(&mut self, _now: f64) -> LiveState {
        if !self.source.is_attached() {
            return LiveState::default();
        }
        let obs = self.source.observe(tl_win::qpc_now());
        let driving = obs.phase == Phase::Live;
        let completed = match self.source.player_index() {
            Some(idx) if driving => self.sample(idx),
            _ => {
                // Known again from the next telemetry sample, never from before.
                self.run = None;
                None
            }
        };
        LiveState {
            driving,
            session_key: obs.session_key,
            run: self.run,
            completed,
        }
    }

    fn track(&mut self) -> Option<String> {
        if !self.source.is_attached() {
            return None;
        }
        let mut bytes = [0u8; size_of::<Scoring>()];
        self.source.copy_stable(SCORING_OFFSET, &mut bytes);
        let s = Scoring::read_from_bytes(&bytes).ok()?;
        let track = cstr(&s.track_name);
        (!track.is_empty()).then_some(track)
    }
}
