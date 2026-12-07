//! [`GameSource`] implementation for Le Mans Ultimate.
//!
//! Reading is strictly passive: the mapping is opened read-only and the
//! game's shared lock (`LMU_SharedMemoryLockData`) is never taken. Holding it
//! would make the game wait for us, and if this thread were preempted while
//! holding it, the game would stall until it ran again. Instead each record is
//! copied twice and accepted only when both copies are identical (the game
//! was not writing in between); otherwise the copy is retried.
//!
//! The data events (`LMU_Data_HoldEvent`/`DataEvent`) are not waited on
//! either: if they are auto-reset events, waiting would take wake-ups away
//! from other tools. The source is polled and notices new telemetry by its
//! `mElapsedTime` changing. Use `tl-dev lmu-probe` to measure the update rate.

use std::io;
use std::time::Duration;

use tl_capture::process::{GameProcess, fnv1a, not_found_as_none};
use tl_capture::steam::{BuildId, game_meta, push_build};
use tl_capture::{GameSource, Observation, PageDesc, Phase, Polling};
use tl_win::SharedMapping;
use tl_win::time::duration_to_qpc;
use zerocopy::FromBytes;

use crate::layout::{
    LAYOUT_SIZE, MAX_VEHICLES, SCORING_OFFSET, Scoring, ScoringFrame, TELEMETRY_OFFSET, Telemetry,
    VehicleScoring, telemetry_offset, vehicle_scoring_offset,
};
use crate::layout::{PLAYER_HAS_VEHICLE_OFFSET, PLAYER_INDEX_OFFSET};
use crate::{
    GAME_ID, LAYOUT, Names, PROCESS_NAME, SCORING_PAGE, STEAM_APP_ID, TELEMETRY_PAGE, cstr,
    session_name,
};

pub const PAGE_TELEMETRY: u16 = 0;
pub const PAGE_SCORING: u16 = 1;

const PAGES: &[PageDesc] = &[
    PageDesc {
        id: PAGE_TELEMETRY,
        name: TELEMETRY_PAGE,
        size: size_of::<Telemetry>(),
        min_interval: Duration::ZERO,
        live_only: true,
    },
    PageDesc {
        id: PAGE_SCORING,
        name: SCORING_PAGE,
        size: size_of::<ScoringFrame>(),
        // Scoring is published at ~5 Hz: no need to look at every poll.
        min_interval: Duration::from_millis(20),
        live_only: true,
    },
];

/// Polling while driving. Measured with `tl-dev lmu-probe`: telemetry comes
/// at ~100 Hz (interval median 10 ms, min 5.4 ms). Sleeping 7 ms after an
/// update and then polling every 1 ms takes ~4 wake-ups per update and can
/// only miss one if two updates came within 8 ms of each other.
pub const DEFAULT_POLLING: Polling = Polling {
    period: Duration::from_millis(1),
    after_step: Duration::from_millis(7),
};

/// How often the session identity is re-read while it is known.
const SESSION_CHECK: Duration = Duration::from_secs(1);
/// Attempts to get two identical copies of a record.
const MAX_COPIES: u32 = 4;

/// `mGamePhase` value for a paused session. A single-player pause (escape
/// menu) does not set it: the phase stays 5 and the data just freezes, see
/// [`FROZEN_AFTER`].
const GAME_PHASE_PAUSED: u8 = 9;
/// Telemetry (100 Hz) not updated for this long while on track = paused.
const FROZEN_AFTER: Duration = Duration::from_millis(500);

// Offsets of the few values read on every poll.
pub(crate) const SCORING_ET: usize = SCORING_OFFSET + core::mem::offset_of!(Scoring, current_et);
const SCORING_FLAGS: usize = SCORING_OFFSET + core::mem::offset_of!(Scoring, game_phase); // game phase, yellow, sector flags 0-1
const SCORING_FLAGS2: usize = SCORING_OFFSET + core::mem::offset_of!(Scoring, sector_flag) + 2; // sector flag 2, start light, red lights, in realtime
pub(crate) const TELEM_ET: usize = core::mem::offset_of!(Telemetry, elapsed_time);
pub(crate) const TELEM_ID: usize = core::mem::offset_of!(Telemetry, id);
const VS_IS_PLAYER: usize = core::mem::offset_of!(VehicleScoring, is_player);
const VS_ID: usize = core::mem::offset_of!(VehicleScoring, id);

const _: () = {
    assert!(core::mem::offset_of!(Scoring, num_vehicles) == 104);
    assert!(core::mem::offset_of!(Scoring, game_phase) == 108);
    assert!(core::mem::offset_of!(Scoring, sector_flag) == 110);
    assert!(core::mem::offset_of!(Scoring, in_realtime) == 115);
    assert!(PLAYER_INDEX_OFFSET - TELEMETRY_OFFSET == 1);
    assert!(PLAYER_HAS_VEHICLE_OFFSET - TELEMETRY_OFFSET == 2);
};

pub struct LmuSource {
    names: Names,
    map: Option<SharedMapping>,
    /// Producer of the mapping (the game or the simulator) while attached.
    process: Option<GameProcess>,
    /// `mElapsedTime` / `mCurrentET` bits of the last recorded copies.
    last_telem: Option<u64>,
    last_scoring: Option<u64>,
    /// Scoring slot of the player (the arrays are not in the same order).
    player_slot: Option<usize>,
    session_key: Option<u64>,
    next_session_check: i64,
    /// Last telemetry `mElapsedTime` seen by `observe` and when it changed.
    observed_et: Option<(u64, i64)>,
    build_id: BuildId,
    /// Second copy for the consistency check (allocated once).
    scratch: Vec<u8>,
    torn_copies: u64,
}

impl LmuSource {
    /// Source for the real game: requires `Le Mans Ultimate.exe` to be running.
    pub fn new() -> Self {
        Self::with_names(Names::Game)
    }

    /// Source for the `tl-dev lmu-sim` simulator: its own mapping name, no
    /// process check. Never picks up the real game.
    pub fn simulated() -> Self {
        Self::with_names(Names::Simulator)
    }

    fn with_names(names: Names) -> Self {
        Self {
            names,
            map: None,
            process: None,
            last_telem: None,
            last_scoring: None,
            player_slot: None,
            session_key: None,
            next_session_check: i64::MIN,
            observed_et: None,
            build_id: BuildId::default(),
            scratch: vec![0; size_of::<Telemetry>().max(size_of::<ScoringFrame>())],
            torn_copies: 0,
        }
    }

    /// Copies during which the game was writing (retried).
    pub fn torn_copies(&self) -> u64 {
        self.torn_copies
    }

    pub(crate) fn map(&self) -> &SharedMapping {
        self.map.as_ref().expect("source not attached")
    }

    /// Player's telemetry slot, if the player is in a car.
    pub(crate) fn player_index(&self) -> Option<usize> {
        // The first four bytes at the telemetry offset: active vehicles, player index,
        // player has vehicle, padding.
        let bytes = self.map().read_u32(TELEMETRY_OFFSET).to_le_bytes();
        let idx = usize::from(bytes[PLAYER_INDEX_OFFSET - TELEMETRY_OFFSET]);
        let has_vehicle = bytes[PLAYER_HAS_VEHICLE_OFFSET - TELEMETRY_OFFSET];
        (has_vehicle != 0 && idx < MAX_VEHICLES).then_some(idx)
    }

    /// Copy `dst.len()` bytes at `offset` until two copies in a row are equal.
    /// Returns false when they never were (`dst` then holds the last copy).
    pub(crate) fn copy_stable(&mut self, offset: usize, dst: &mut [u8]) -> bool {
        let map = self.map.as_ref().expect("source not attached");
        let scratch = &mut self.scratch[..dst.len()];
        map.copy_range_to(offset, dst);
        for _ in 1..MAX_COPIES {
            map.copy_range_to(offset, scratch);
            if scratch == dst {
                return true;
            }
            self.torn_copies += 1;
            dst.copy_from_slice(scratch);
        }
        false
    }

    /// Scoring slot of the player's vehicle (cached while it stays valid).
    pub(crate) fn find_player_slot(&mut self, telem_id: u32) -> Option<usize> {
        let map = self.map();
        let is_player = |slot: usize| {
            let o = vehicle_scoring_offset(slot);
            // `mIsPlayer` is the first byte of a 4-byte group.
            map.read_u32(o + VS_IS_PLAYER).to_le_bytes()[0] != 0
                && map.read_u32(o + VS_ID) == telem_id
        };
        if let Some(s) = self.player_slot.filter(|&s| is_player(s)) {
            return Some(s);
        }
        let n = usize::try_from(
            map.read_i32(SCORING_OFFSET + core::mem::offset_of!(Scoring, num_vehicles)),
        )
        .unwrap_or(0)
        .min(MAX_VEHICLES);
        self.player_slot = (0..n).find(|&s| is_player(s));
        self.player_slot
    }

    /// Session scoring and the player's telemetry, each copied until stable.
    /// `None` when the player is not in a car or a record does not parse.
    fn player_records(&mut self) -> Option<(Scoring, Telemetry)> {
        let idx = self.player_index()?;
        let mut scoring = [0u8; size_of::<Scoring>()];
        self.copy_stable(SCORING_OFFSET, &mut scoring);
        let mut telem = [0u8; size_of::<Telemetry>()];
        self.copy_stable(telemetry_offset(idx), &mut telem);
        Some((
            Scoring::read_from_bytes(&scoring).ok()?,
            Telemetry::read_from_bytes(&telem).ok()?,
        ))
    }

    /// The player's car, the same value recordings store as `car`. `None`
    /// when the player is not in a car.
    pub(crate) fn car(&mut self) -> Option<String> {
        let (_, t) = self.player_records()?;
        Some(car_name(&t)).filter(|c| !c.is_empty())
    }

    /// The player's class from its scoring record, normalised. `None` when
    /// the player is not in a car or the class is unknown.
    fn player_class(&mut self) -> Option<&'static str> {
        let (_, t) = self.player_records()?;
        let slot = self.find_player_slot(u32::try_from(t.id).ok()?)?;
        let mut raw = [0u8; size_of::<VehicleScoring>()];
        self.copy_stable(vehicle_scoring_offset(slot), &mut raw);
        let v = VehicleScoring::read_from_bytes(&raw).ok()?;
        let class = v.vehicle_class;
        crate::classes::normalise_class(&cstr(&class))
    }

    /// Identity of the session: track, session number and the player's car.
    fn read_session_key(&mut self) -> Option<u64> {
        let (s, t) = self.player_records()?;
        if s.track_name[0] == 0 {
            return None;
        }
        Some(session_hash(&s.track_name, s.session, &t.vehicle_name))
    }
}

/// The car's name as recordings store it: the model, or the vehicle name
/// when the model is empty.
fn car_name(t: &Telemetry) -> String {
    let model = cstr(&t.vehicle_model);
    if model.is_empty() {
        cstr(&t.vehicle_name)
    } else {
        model
    }
}

/// The text of a NUL-terminated name buffer. The game leaves changing junk
/// after the terminator (seen in `mTrackName`), so it must not be compared.
fn name_bytes(buf: &[u8]) -> &[u8] {
    &buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]
}

/// FNV-1a over the fields identifying a session.
fn session_hash(track_name: &[u8], session: i32, vehicle_name: &[u8]) -> u64 {
    fnv1a(
        name_bytes(track_name)
            .iter()
            .chain(&[0])
            .chain(&session.to_le_bytes())
            .chain(name_bytes(vehicle_name)),
    )
}

impl Default for LmuSource {
    fn default() -> Self {
        Self::new()
    }
}

/// Map the game state to a phase.
fn phase(has_vehicle: bool, in_realtime: bool, game_phase: u8, frozen: bool) -> Phase {
    if !has_vehicle || !in_realtime {
        Phase::Menu
    } else if game_phase == GAME_PHASE_PAUSED || frozen {
        Phase::Paused
    } else {
        Phase::Live
    }
}

impl GameSource for LmuSource {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn pages(&self) -> &'static [PageDesc] {
        PAGES
    }

    fn attach(&mut self) -> io::Result<bool> {
        let Some(map) =
            not_found_as_none(SharedMapping::open_read(self.names.mapping(), LAYOUT_SIZE))?
        else {
            return Ok(false);
        };
        let Some(process) = GameProcess::producer(
            self.names == Names::Simulator,
            PROCESS_NAME,
            crate::SIM_PID_MAPPING,
        )?
        else {
            return Ok(false);
        };
        self.process = Some(process);
        self.map = Some(map);
        if self.names == Names::Game {
            self.build_id.lookup(STEAM_APP_ID);
        }
        self.reset_change_tracking();
        self.player_slot = None;
        self.next_session_check = i64::MIN;
        Ok(true)
    }

    fn detach(&mut self) {
        self.map = None;
        self.process = None;
        self.session_key = None;
        self.observed_et = None;
    }

    fn is_attached(&self) -> bool {
        self.map.is_some()
    }

    fn alive(&mut self) -> bool {
        self.process.as_mut().is_none_or(GameProcess::alive)
    }

    fn observe(&mut self, now: i64) -> Observation {
        let idx = self.player_index();
        let map = self.map();
        let game_phase = map.read_u32(SCORING_FLAGS).to_le_bytes()[0];
        let in_realtime = map.read_u32(SCORING_FLAGS2).to_le_bytes()[3] != 0;
        let counter = idx.map_or(0, |i| map.read_u64(telemetry_offset(i) + TELEM_ET) as i64);
        let frozen = match self.observed_et {
            Some((et, since)) if et == counter as u64 => {
                now - since >= duration_to_qpc(FROZEN_AFTER)
            }
            _ => {
                self.observed_et = Some((counter as u64, now));
                false
            }
        };
        let phase = phase(idx.is_some(), in_realtime, game_phase, frozen);

        if phase == Phase::Menu {
            self.session_key = None;
        } else if self.session_key.is_none() || now >= self.next_session_check {
            self.next_session_check = now + duration_to_qpc(SESSION_CHECK);
            self.session_key = self.read_session_key();
        }
        Observation {
            phase,
            physics_counter: counter,
            session_key: self.session_key,
        }
    }

    fn read_if_changed(&mut self, page: u16, buf: &mut [u8]) -> bool {
        let Some(idx) = self.player_index() else {
            return false;
        };
        match page {
            PAGE_TELEMETRY => {
                let off = telemetry_offset(idx);
                let et = self.map().read_u64(off + TELEM_ET);
                if self.last_telem == Some(et) {
                    return false;
                }
                self.copy_stable(off, buf);
                self.last_telem = Some(u64::from_le_bytes(
                    buf[TELEM_ET..TELEM_ET + 8].try_into().expect("8 bytes"),
                ));
                true
            }
            PAGE_SCORING => {
                let et = self.map().read_u64(SCORING_ET);
                if self.last_scoring == Some(et) {
                    return false;
                }
                let telem_id = self.map().read_u32(telemetry_offset(idx) + TELEM_ID);
                let (info, player) = buf.split_at_mut(size_of::<Scoring>());
                self.copy_stable(SCORING_OFFSET, info);
                match self.find_player_slot(telem_id) {
                    Some(slot) => {
                        self.copy_stable(vehicle_scoring_offset(slot), player);
                    }
                    None => player.fill(0),
                }
                self.last_scoring = Some(et);
                true
            }
            _ => false,
        }
    }

    fn reset_change_tracking(&mut self) {
        self.last_telem = None;
        self.last_scoring = None;
    }

    fn session_meta(&mut self) -> Vec<(String, String)> {
        use tl_format::meta;
        let mut m = game_meta(GAME_ID, LAYOUT);
        if let Some((s, t)) = self.player_records() {
            m.push((meta::CAR.to_string(), car_name(&t)));
            m.push((meta::TRACK.to_string(), cstr(&s.track_name)));
            m.push(("session".to_string(), session_name(s.session).to_string()));
            m.push(("vehicle_name".to_string(), cstr(&t.vehicle_name)));
            m.push((
                "track_length_m".to_string(),
                format!("{:.1}", { s.lap_dist }),
            ));
        }
        if let Some(class) = self.player_class() {
            m.push((meta::CLASS.to_string(), class.to_string()));
        }
        let version = self.map().read_i32(crate::layout::GAME_VERSION_OFFSET);
        m.push(("game_version".to_string(), version.to_string()));
        push_build(&mut m, &self.build_id);
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_key_ignores_bytes_after_the_name() {
        let mut a = [0u8; 64];
        a[..5].copy_from_slice(b"Monza");
        let mut b = a;
        b[6..10].copy_from_slice(&[0x3e, 0xb6, 0x1f, 0x53]);
        let car = *b"Car #23\0";
        assert_eq!(session_hash(&a, 1, &car), session_hash(&b, 1, &car));
        assert_ne!(session_hash(&a, 1, &car), session_hash(&a, 5, &car));
        let mut c = a;
        c[..5].copy_from_slice(b"Spa\0\0");
        assert_ne!(session_hash(&a, 1, &car), session_hash(&c, 1, &car));
    }

    #[test]
    fn phase_from_scoring() {
        assert_eq!(phase(false, true, 5, false), Phase::Menu);
        assert_eq!(phase(true, false, 5, false), Phase::Menu);
        assert_eq!(phase(true, false, 5, true), Phase::Menu);
        assert_eq!(phase(true, true, 5, false), Phase::Live);
        assert_eq!(phase(true, true, 5, true), Phase::Paused);
        assert_eq!(phase(true, true, GAME_PHASE_PAUSED, false), Phase::Paused);
    }
}
