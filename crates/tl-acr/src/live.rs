//! [`LiveSource`] for Assetto Corsa Rally: the stage clock and distance from
//! the graphics page, split into runs like the recording decoder does
//! ([`RunTracker`]). Reads only a few values per poll, read-only. Whole
//! pages are copied only when asked for ([`LiveSource::read_page`]).

use std::io;

use core::mem::offset_of;
use tl_capture::{GameSource, Phase};
use tl_live::{Completed, LiveSource, LiveState, RunProgress};

use crate::runs::{GfxSample, RunTracker, parse_clock_units};
use crate::source::{AcrSource, MAX_RETRIES};
use crate::{GAME_ID, Graphics, Page, utf16_units, wstr};

const CLOCK: usize = offset_of!(Graphics, current_time);
const CLOCK_LEN: usize = size_of::<[u16; 15]>();
const DISTANCE: usize = offset_of!(Graphics, distance_traveled);
const _: () = assert!(CLOCK.is_multiple_of(4) && DISTANCE.is_multiple_of(4));

pub struct AcrLive {
    /// Detection, game state and session identity are those of the capture source.
    source: AcrSource,
    /// Packet id of the last graphics sample.
    last_gfx: Option<i32>,
    tracker: RunTracker,
    run: Option<RunProgress>,
}

impl AcrLive {
    /// Live source for the real game (requires `acr.exe`).
    pub fn new() -> Self {
        Self::with(AcrSource::new())
    }

    /// Live source for the `tl-dev sim` simulator.
    pub fn simulated() -> Self {
        Self::with(AcrSource::simulated())
    }

    fn with(source: AcrSource) -> Self {
        Self {
            source,
            last_gfx: None,
            tracker: RunTracker::new(),
            run: None,
        }
    }

    /// Sample the stage clock and distance if graphics changed since the
    /// last sample.
    fn sample(&mut self, now: f64) -> Option<Completed> {
        let id = self.source.graphics_id();
        if self.last_gfx == Some(id) {
            return None;
        }
        self.last_gfx = Some(id);
        let graphics = self.source.map(Page::Graphics);
        let mut bytes = [0u8; CLOCK_LEN];
        graphics.copy_range_to(CLOCK, &mut bytes);
        let step = self.tracker.push(GfxSample {
            t: now,
            clock: parse_clock_units(utf16_units(&bytes)),
            dist: f32::from_bits(graphics.read_u32(DISTANCE)),
        });
        self.run = Some(RunProgress {
            id: step.id,
            time: step.time,
            dist: step.dist,
        });
        step.finished.map(|time| Completed { id: step.id, time })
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
        let ok = self.source.attach()?;
        if ok {
            self.last_gfx = None;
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

    fn poll(&mut self, now: f64) -> LiveState {
        if !self.source.is_attached() {
            return LiveState::default();
        }
        let obs = self.source.observe(tl_win::qpc_now());
        let driving = obs.phase == Phase::Live;
        // Like the recordings: only graphics samples taken while driving.
        let completed = if driving {
            self.sample(now)
        } else {
            // After a menu, pause or restart, the run is known again from
            // the next graphics sample, never from before.
            self.run = None;
            None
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
        let track = wstr(&self.source.read_static().track);
        (!track.trim().is_empty()).then_some(track)
    }

    fn car(&mut self) -> Option<String> {
        if !self.source.is_attached() {
            return None;
        }
        let car = wstr(&self.source.read_static().car_model);
        (!car.trim().is_empty()).then_some(car)
    }

    /// Physics and graphics are copied like the capture source does: again
    /// while the packet id changes during the copy. The static page has no
    /// packet id; it only changes when a stage is loaded and is copied once.
    fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool {
        if !self.source.is_attached() {
            return false;
        }
        let Some(page) = Page::ALL.into_iter().find(|p| p.name() == page) else {
            return false;
        };
        let map = self.source.map(page);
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
    use crate::{Names, Physics, Static, page_channels};
    use tl_win::OwnedMapping;
    use zerocopy::{FromZeros, IntoBytes};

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
