//! [`LiveSource`] for Assetto Corsa Rally: the stage clock and distance from
//! the graphics page, split into runs like the recording decoder does
//! ([`RunTracker`]). Reads only a few values per poll, read-only. Whole
//! pages are copied only when asked for ([`LiveSource::read_page`]).

use std::io;

use core::mem::offset_of;
use tl_capture::Phase;
use tl_capture::process::{GameProcess, not_found_as_none};
use tl_live::{Completed, LiveSource, LiveState, RunProgress};
use zerocopy::{FromZeros, IntoBytes};

use crate::runs::{GfxSample, RunTracker, parse_clock_units};
use crate::source::{LIVENESS_OFFSETS, MAX_RETRIES, Maps, STATIC_CHECK, phase, session_key};
use crate::{GAME_ID, Graphics, Names, PROCESS_NAME, Page, Static, utf16_units, wstr};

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
        let Some(maps) = not_found_as_none(Maps::open(self.names))? else {
            return Ok(false);
        };
        // The same names are used by AC1/ACC: require acr.exe.
        let Some(process) = GameProcess::producer(
            self.names == Names::Simulator,
            PROCESS_NAME,
            crate::SIM_PID_MAPPING,
        )?
        else {
            return Ok(false);
        };
        self.process = Some(process);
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
            maps.graphics.read_i32(offset_of!(Graphics, status)),
            self.session_key.is_some(),
            physics_zeroed,
        );
        let mut completed = None;
        let id = maps.graphics.read_i32(
            Page::Graphics
                .packet_id_offset()
                .expect("graphics has a packet id"),
        );
        // Like the recordings: only graphics samples taken while driving.
        if phase == Phase::Live && self.last_gfx != Some(id) {
            self.last_gfx = Some(id);
            let mut bytes = [0u8; CLOCK_LEN];
            maps.graphics.copy_range_to(CLOCK, &mut bytes);
            let step = self.tracker.push(GfxSample {
                t: now,
                clock: parse_clock_units(utf16_units(&bytes)),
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

    fn car(&mut self) -> Option<String> {
        self.maps.as_ref()?;
        self.refresh_static();
        let car = wstr(&self.statics.car_model);
        (!car.trim().is_empty()).then_some(car)
    }

    /// Physics and graphics are copied like the capture source does: again
    /// while the packet id changes during the copy. The static page has no
    /// packet id; it only changes when a stage is loaded and is copied once.
    fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool {
        let Some(maps) = &self.maps else {
            return false;
        };
        let Some(page) = Page::ALL.into_iter().find(|p| p.name() == page) else {
            return false;
        };
        let map = maps.page(page);
        buf.resize(page.size(), 0);
        match page.packet_id_offset() {
            Some(id) => map.copy_consistent(id, buf, MAX_RETRIES).clean,
            None => {
                map.copy_to(buf);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Physics, page_channels};
    use tl_win::OwnedMapping;

    /// The simulator's mappings (physics, graphics, static), or `None` when
    /// they already exist (`tl-dev sim` is running).
    fn simulator_maps() -> Option<Vec<OwnedMapping>> {
        Page::ALL
            .into_iter()
            .map(|p| OwnedMapping::create(p.mapping_name_for(Names::Simulator), p.size()))
            .collect::<io::Result<Vec<_>>>()
            .map_err(|e| assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}"))
            .ok()
    }

    fn value(page: Page, name: &str, raw: &[u8]) -> f32 {
        page_channels(page)
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no channel {name}"))
            .value(raw)
    }

    #[test]
    fn read_page_copies_the_simulator_pages() {
        let mut live = AcrLive::simulated();
        let mut buf = Vec::new();
        assert!(!live.read_page("physics", &mut buf), "not attached");

        let Some(mut maps) = simulator_maps() else {
            eprintln!("skipped: the simulator mappings already exist (tl-dev sim running?)");
            return;
        };
        assert!(live.attach().unwrap());

        let mut physics = Physics::new_zeroed();
        physics.packet_id = 7;
        physics.speed_kmh = 123.5;
        physics.gear = 4;
        maps[0].write(0, physics.as_bytes());
        let mut graphics = Graphics::new_zeroed();
        graphics.packet_id = 3;
        graphics.distance_traveled = 1234.5;
        maps[1].write(0, graphics.as_bytes());
        let mut statics = Static::new_zeroed();
        statics.max_rpm = 7800;
        maps[2].write(0, statics.as_bytes());

        // A longer buffer is shortened, its allocation reused.
        buf = vec![0xAA; Page::Physics.size() * 2];
        let capacity = buf.capacity();
        assert!(live.read_page("physics", &mut buf));
        assert_eq!(buf, physics.as_bytes());
        assert_eq!(buf.capacity(), capacity);
        assert_eq!(value(Page::Physics, "speed_kmh", &buf), 123.5);
        assert_eq!(value(Page::Physics, "gear", &buf), 3.0);

        assert!(live.read_page("graphics", &mut buf));
        assert_eq!(buf, graphics.as_bytes());
        assert_eq!(value(Page::Graphics, "distance_traveled", &buf), 1234.5);

        assert!(live.read_page("static", &mut buf));
        assert_eq!(buf, statics.as_bytes());
        assert_eq!(value(Page::Static, "max_rpm", &buf), 7800.0);

        assert!(!live.read_page("telemetry", &mut buf), "unknown page");
        assert!(!live.read_page("", &mut buf), "unknown page");

        live.detach();
        assert!(!live.read_page("physics", &mut buf), "detached");
    }
}
