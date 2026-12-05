//! [`LiveSource`] for Assetto Corsa Rally: the stage clock and distance from
//! the graphics page, split into runs like the recording decoder does
//! ([`RunTracker`]). Reads only a few values per poll, read-only.

use std::io;

use core::mem::offset_of;
use tl_capture::Phase;
use tl_capture::process::GameProcess;
use tl_live::{Completed, LiveSource, LiveState, RunProgress};
use zerocopy::{FromZeros, IntoBytes};

use crate::runs::{GfxSample, RunTracker, parse_clock_units};
use crate::source::{LIVENESS_OFFSETS, Maps, STATIC_CHECK, phase, session_key};
use crate::{GAME_ID, Graphics, Names, PROCESS_NAME, Static, wstr};

const CLOCK: usize = offset_of!(Graphics, current_time);
const CLOCK_LEN: usize = size_of::<[u16; 15]>();
const DISTANCE: usize = offset_of!(Graphics, distance_traveled);
const _: () = assert!(CLOCK.is_multiple_of(4) && DISTANCE.is_multiple_of(4));

pub struct AcrLive {
    names: Names,
    maps: Option<Maps>,
    process: Option<GameProcess>,
    statics: Static,
    session_key: Option<u64>,
    /// When the static page is read again (seconds, see [`LiveSource::poll`]).
    next_static_check: f64,
    /// Packet id of the last graphics sample.
    last_gfx: Option<i32>,
    tracker: RunTracker,
    run: Option<RunProgress>,
}

impl AcrLive {
    /// Live source for the real game (requires `acr.exe`).
    pub fn new() -> Self {
        Self::with_names(Names::Game)
    }

    /// Live source for the `tl-dev sim` simulator.
    pub fn simulated() -> Self {
        Self::with_names(Names::Simulator)
    }

    fn with_names(names: Names) -> Self {
        Self {
            names,
            maps: None,
            process: None,
            statics: Static::new_zeroed(),
            session_key: None,
            next_static_check: f64::MIN,
            last_gfx: None,
            tracker: RunTracker::new(),
            run: None,
        }
    }

    fn refresh_static(&mut self) {
        if let Some(maps) = &self.maps {
            maps.statics.copy_to(self.statics.as_mut_bytes());
            self.session_key = session_key(&self.statics);
        }
    }
}

impl Default for AcrLive {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveSource for AcrLive {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn attach(&mut self) -> io::Result<bool> {
        let maps = match Maps::open(self.names) {
            Ok(maps) => maps,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        self.process = Some(match self.names {
            // The same names are used by AC1/ACC: require acr.exe.
            Names::Game => match GameProcess::find(PROCESS_NAME)? {
                Some(p) => p,
                None => return Ok(false),
            },
            Names::Simulator => GameProcess::simulator(crate::SIM_PID_MAPPING),
        });
        self.maps = Some(maps);
        self.next_static_check = f64::MIN;
        self.last_gfx = None;
        Ok(true)
    }

    fn detach(&mut self) {
        self.maps = None;
        self.process = None;
        self.session_key = None;
        self.run = None;
    }

    fn is_attached(&self) -> bool {
        self.maps.is_some()
    }

    fn alive(&mut self) -> bool {
        self.process.as_mut().is_none_or(GameProcess::alive)
    }

    fn poll(&mut self, now: f64) -> LiveState {
        if self.maps.is_none() {
            return LiveState::default();
        }
        if self.session_key.is_none() || now >= self.next_static_check {
            self.next_static_check = now + STATIC_CHECK.as_secs_f64();
            self.refresh_static();
        }
        let Some(maps) = &self.maps else {
            return LiveState::default();
        };
        let physics_zeroed = LIVENESS_OFFSETS
            .iter()
            .all(|&o| maps.physics.read_i32(o) == 0);
        let phase = phase(
            maps.graphics.read_i32(4),
            self.session_key.is_some(),
            physics_zeroed,
        );
        let mut completed = None;
        let id = maps.graphics.read_i32(0);
        // Like the recordings: only graphics samples taken while driving.
        if phase == Phase::Live && self.last_gfx != Some(id) {
            self.last_gfx = Some(id);
            let mut bytes = [0u8; CLOCK_LEN];
            maps.graphics.copy_range_to(CLOCK, &mut bytes);
            let mut units = [0u16; CLOCK_LEN / 2];
            for (u, b) in units.iter_mut().zip(bytes.as_chunks::<2>().0) {
                *u = u16::from_le_bytes(*b);
            }
            let step = self.tracker.push(GfxSample {
                t: now,
                clock: parse_clock_units(&units),
                dist: f32::from_bits(maps.graphics.read_u32(DISTANCE)),
            });
            completed = step.finished.map(|time| Completed { id: step.id, time });
            self.run = Some(RunProgress {
                id: step.id,
                time: step.time,
                dist: step.dist,
            });
        }
        if phase != Phase::Live {
            // After a menu, pause or restart, the run is known again from
            // the next graphics sample, never from before.
            self.run = None;
        }
        LiveState {
            driving: phase == Phase::Live,
            session_key: self.session_key,
            run: self.run,
            completed,
        }
    }

    fn track(&mut self) -> Option<String> {
        self.maps.as_ref()?;
        self.refresh_static();
        let track = wstr(&self.statics.track);
        (!track.trim().is_empty()).then_some(track)
    }
}
