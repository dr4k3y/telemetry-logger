//! [`GameSource`] implementation for Assetto Corsa Rally.

use std::io;
use std::time::Duration;

use tl_capture::process::{GameProcess, fnv1a, not_found_as_none};
use tl_capture::steam::{BuildId, game_meta, push_build};
use tl_capture::{GameSource, Observation, PageDesc, Phase, Polling};
use tl_win::SharedMapping;
use tl_win::time::duration_to_qpc;
use zerocopy::{FromZeros, IntoBytes};

use crate::{
    GAME_ID, Graphics, LAYOUT, Names, PROCESS_NAME, Page, Physics, STEAM_APP_ID, Static, Status,
    wstr,
};

pub const PAGE_PHYSICS: u16 = 0;
pub const PAGE_GRAPHICS: u16 = 1;
pub const PAGE_STATIC: u16 = 2;

/// Polling tuned for ACR physics: about 320 Hz (see `native_hz` in tl-games)
/// but irregular (median 3 ms, ~2 % of steps less than 1 ms apart).
/// Sleeping 1.5 ms after a step, then polling every 0.25 ms, halved the
/// missed steps on a 30 s trace and cut wake-ups by ~20 % compared to a
/// fixed 0.5 ms (docs/acr-shared-memory.md).
pub const DEFAULT_POLLING: Polling = Polling {
    period: Duration::from_micros(250),
    after_step: Duration::from_micros(1500),
};

const PAGES: &[PageDesc] = &[
    PageDesc {
        id: PAGE_PHYSICS,
        name: Page::Physics.name(),
        size: Page::Physics.size(),
        min_interval: Duration::ZERO,
        live_only: true,
    },
    PageDesc {
        id: PAGE_GRAPHICS,
        name: Page::Graphics.name(),
        size: Page::Graphics.size(),
        // Graphics updates every rendered frame; ~60 Hz is plenty for
        // timing, position and HUD state.
        min_interval: Duration::from_millis(15),
        live_only: true,
    },
    PageDesc {
        id: PAGE_STATIC,
        name: Page::Static.name(),
        size: Page::Static.size(),
        min_interval: Duration::from_secs(1),
        live_only: false,
    },
];

/// How often the static page is re-read to detect a new car or stage.
const STATIC_CHECK: Duration = Duration::from_secs(1);
/// Retries of a torn copy before accepting it.
pub(crate) const MAX_RETRIES: u32 = 2;

/// Physics fields that are never zero while driving (Kelvin temperatures).
/// ACR zeroes the whole physics page while the game is paused.
const LIVENESS_OFFSETS: [usize; 3] = [
    core::mem::offset_of!(Physics, air_temp),
    core::mem::offset_of!(Physics, water_temp),
    core::mem::offset_of!(Physics, tyre_core_temperature),
];

struct Maps {
    physics: SharedMapping,
    graphics: SharedMapping,
    statics: SharedMapping,
}

impl Maps {
    fn open(names: Names) -> io::Result<Self> {
        let open = |p: Page| SharedMapping::open_read(p.mapping_name_for(names), p.size());
        Ok(Self {
            physics: open(Page::Physics)?,
            graphics: open(Page::Graphics)?,
            statics: open(Page::Static)?,
        })
    }
}

pub struct AcrSource {
    names: Names,
    maps: Option<Maps>,
    /// Producer of the mappings (the game or the simulator) while attached.
    process: Option<GameProcess>,
    /// Last copied packet id of physics and graphics.
    last_ids: [Option<i32>; 2],
    static_page: Static,
    last_static: Static,
    static_recorded: bool,
    session_key: Option<u64>,
    next_static_check: i64,
    build_id: BuildId,
}

impl AcrSource {
    /// Source for the real game: requires `acr.exe` to be running.
    pub fn new() -> Self {
        Self::with_names(Names::Game)
    }

    /// Source for the `tl-dev sim` simulator: its own mapping names, no
    /// process check. Never picks up the real game.
    pub fn simulated() -> Self {
        Self::with_names(Names::Simulator)
    }

    fn with_names(names: Names) -> Self {
        Self {
            names,
            maps: None,
            process: None,
            last_ids: [None; 2],
            static_page: Static::new_zeroed(),
            last_static: Static::new_zeroed(),
            static_recorded: false,
            session_key: None,
            next_static_check: i64::MIN,
            build_id: BuildId::default(),
        }
    }

    fn maps(&self) -> &Maps {
        self.maps.as_ref().expect("source not attached")
    }

    /// The mapping of `page`. Panics when not attached.
    pub(crate) fn map(&self, page: Page) -> &SharedMapping {
        let maps = self.maps();
        match page {
            Page::Physics => &maps.physics,
            Page::Graphics => &maps.graphics,
            Page::Static => &maps.statics,
        }
    }

    /// Packet id of the graphics page. Panics when not attached.
    pub(crate) fn graphics_id(&self) -> i32 {
        self.maps().graphics.read_i32(
            Page::Graphics
                .packet_id_offset()
                .expect("graphics has a packet id"),
        )
    }

    /// Copy the static page again and return it. This also updates the
    /// session key. Panics when not attached.
    pub(crate) fn read_static(&mut self) -> &Static {
        self.refresh_static();
        &self.static_page
    }

    fn refresh_static(&mut self) {
        let maps = self.maps.as_ref().expect("source not attached");
        maps.statics.copy_to(self.static_page.as_mut_bytes());
        self.session_key = session_key(&self.static_page);
    }
}

impl Default for AcrSource {
    fn default() -> Self {
        Self::new()
    }
}

/// Identity of the loaded car and stage; `None` while the page is empty (menu).
fn session_key(s: &Static) -> Option<u64> {
    if s.car_model[0] == 0 && s.track[0] == 0 {
        return None;
    }
    Some(fnv1a(
        s.car_model
            .as_bytes()
            .iter()
            .chain(s.track.as_bytes())
            .chain(s.track_configuration.as_bytes()),
    ))
}

/// Map the game state to a phase.
///
/// ACR (verified on build 26756580) never fills `status`: it stays 0
/// (`AC_OFF`) even while driving. Instead:
/// - menu: the static page is empty and nothing updates,
/// - pause: the physics counter keeps running (~620 Hz) but the page is
///   zeroed, and graphics stops,
/// - driving: stage loaded and physics filled with real values.
///
/// Real ACC-style status values are still honoured in case a future build sets them.
fn phase(status: i32, stage_loaded: bool, physics_zeroed: bool) -> Phase {
    match Status::from(status) {
        Status::Live => Phase::Live,
        Status::Pause => Phase::Paused,
        Status::Replay => Phase::Replay,
        Status::Off | Status::Unknown(_) if !stage_loaded => Phase::Menu,
        Status::Off | Status::Unknown(_) if physics_zeroed => Phase::Paused,
        Status::Off | Status::Unknown(_) => Phase::Live,
    }
}

impl GameSource for AcrSource {
    fn game_id(&self) -> &'static str {
        GAME_ID
    }

    fn pages(&self) -> &'static [PageDesc] {
        PAGES
    }

    fn attach(&mut self) -> io::Result<bool> {
        // Opening the mappings is cheap; scanning the process list is not,
        // so only scan once the mappings exist.
        let Some(maps) = not_found_as_none(Maps::open(self.names))? else {
            return Ok(false);
        };
        // Watch the producer process so we notice when it exits: our open
        // handles keep the mappings alive after that, frozen.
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
        self.build_id.lookup(STEAM_APP_ID);
        self.last_ids = [None; 2];
        self.static_recorded = false;
        self.next_static_check = i64::MIN;
        Ok(true)
    }

    fn detach(&mut self) {
        self.maps = None;
        self.process = None;
        self.session_key = None;
    }

    fn is_attached(&self) -> bool {
        self.maps.is_some()
    }

    fn alive(&mut self) -> bool {
        // Our handle keeps the mapping alive after the game exits, so the
        // process is the only reliable signal.
        self.process.as_mut().is_none_or(GameProcess::alive)
    }

    fn observe(&mut self, now: i64) -> Observation {
        // Until a stage is loaded, check on every (slow, idle) poll so that
        // recording starts without delay; afterwards once per second.
        if self.session_key.is_none() || now >= self.next_static_check {
            self.next_static_check = now + duration_to_qpc(STATIC_CHECK);
            self.refresh_static();
        }
        let maps = self.maps();
        let physics_zeroed = LIVENESS_OFFSETS
            .iter()
            .all(|&o| maps.physics.read_i32(o) == 0);
        Observation {
            phase: phase(
                maps.graphics
                    .read_i32(core::mem::offset_of!(Graphics, status)),
                self.session_key.is_some(),
                physics_zeroed,
            ),
            physics_counter: i64::from(
                maps.physics.read_i32(
                    Page::Physics
                        .packet_id_offset()
                        .expect("physics has a packet id"),
                ),
            ),
            session_key: self.session_key,
        }
    }

    fn read_if_changed(&mut self, page: u16, buf: &mut [u8]) -> bool {
        let maps = self.maps.as_ref().expect("source not attached");
        match page {
            PAGE_PHYSICS | PAGE_GRAPHICS => {
                let (map, slot, id_page) = if page == PAGE_PHYSICS {
                    (&maps.physics, 0, Page::Physics)
                } else {
                    (&maps.graphics, 1, Page::Graphics)
                };
                let id = map.read_i32(
                    id_page
                        .packet_id_offset()
                        .expect("physics and graphics have packet ids"),
                );
                if self.last_ids[slot] == Some(id) {
                    return false;
                }
                map.copy_consistent(0, buf, MAX_RETRIES);
                self.last_ids[slot] = Some(i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]));
                true
            }
            PAGE_STATIC => {
                maps.statics.copy_to(buf);
                if self.static_recorded && buf == self.last_static.as_bytes() {
                    return false;
                }
                self.last_static.as_mut_bytes().copy_from_slice(buf);
                self.static_recorded = true;
                true
            }
            _ => false,
        }
    }

    fn reset_change_tracking(&mut self) {
        self.last_ids = [None; 2];
        self.static_recorded = false;
    }

    fn session_meta(&mut self) -> Vec<(String, String)> {
        use tl_format::meta;
        self.refresh_static();
        let s = &self.static_page;
        let mut m = game_meta(GAME_ID, LAYOUT);
        m.extend([
            (meta::CAR.to_string(), wstr(&s.car_model)),
            (meta::TRACK.to_string(), wstr(&s.track)),
            ("sm_version".to_string(), wstr(&s.sm_version)),
            ("ac_version".to_string(), wstr(&s.ac_version)),
        ]);
        if let Some(class) = crate::cars::class_of(&wstr(&s.car_model)) {
            m.push((meta::CLASS.to_string(), class.to_string()));
        }
        push_build(&mut m, &self.build_id);
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_car(car: &str, track: &str) -> Static {
        let mut s = Static::new_zeroed();
        crate::fill_utf16(&mut s.car_model, car);
        crate::fill_utf16(&mut s.track, track);
        s
    }

    #[test]
    fn phase_from_stage_and_zeroed_physics() {
        assert_eq!(phase(0, true, false), Phase::Live);
        assert_eq!(phase(0, true, true), Phase::Paused);
        assert_eq!(phase(0, false, true), Phase::Menu);
        assert_eq!(phase(0, false, false), Phase::Menu);
        assert_eq!(phase(3, true, false), Phase::Paused);
        assert_eq!(phase(1, true, false), Phase::Replay);
    }

    #[test]
    fn session_key_identifies_car_and_stage() {
        assert_eq!(session_key(&Static::new_zeroed()), None);
        let a = session_key(&with_car("Fiat 131", "Sanremo"));
        let b = session_key(&with_car("Fiat 131", "Monte Carlo"));
        assert!(a.is_some() && b.is_some() && a != b);
        let mut s = with_car("Fiat 131", "Sanremo");
        s.max_rpm = 8000;
        assert_eq!(session_key(&s), a, "other fields do not matter");
    }
}
