//! [`GameSource`] implementation for Assetto Corsa Rally.

use std::io;
use std::time::Duration;

use tl_capture::{GameSource, Observation, PageDesc, Phase};
use tl_win::time::duration_to_qpc;
use tl_win::{SharedMapping, find_process};
use zerocopy::{FromZeros, IntoBytes};

use crate::{PROCESS_NAME, Page, STEAM_APP_ID, Static, Status, wstr};

pub const PAGE_PHYSICS: u16 = 0;
pub const PAGE_GRAPHICS: u16 = 1;
pub const PAGE_STATIC: u16 = 2;

/// Layout identifier stored in recordings (decoder selection).
pub const LAYOUT: &str = "acc-1.8";

const PAGES: &[PageDesc] = &[
    PageDesc {
        id: PAGE_PHYSICS,
        name: "physics",
        size: Page::Physics.size(),
        min_interval: Duration::ZERO,
        live_only: true,
    },
    PageDesc {
        id: PAGE_GRAPHICS,
        name: "graphics",
        size: Page::Graphics.size(),
        // Graphics updates every rendered frame; ~60 Hz is plenty for
        // timing, position and HUD state.
        min_interval: Duration::from_millis(15),
        live_only: true,
    },
    PageDesc {
        id: PAGE_STATIC,
        name: "static",
        size: Page::Static.size(),
        min_interval: Duration::from_secs(1),
        live_only: false,
    },
];

/// How often the static page is re-read to detect a new car or stage.
const STATIC_CHECK: Duration = Duration::from_secs(1);
/// Retries of a torn copy before accepting it.
const MAX_RETRIES: u32 = 2;

struct Maps {
    physics: SharedMapping,
    graphics: SharedMapping,
    statics: SharedMapping,
}

impl Maps {
    fn open() -> io::Result<Self> {
        let open = |p: Page| SharedMapping::open_read(p.mapping_name(), p.size());
        Ok(Self {
            physics: open(Page::Physics)?,
            graphics: open(Page::Graphics)?,
            statics: open(Page::Static)?,
        })
    }
}

pub struct AcrSource {
    check_process: bool,
    maps: Option<Maps>,
    /// Last copied packet id of physics and graphics.
    last_ids: [Option<i32>; 2],
    static_page: Static,
    last_static: Static,
    static_recorded: bool,
    session_key: Option<u64>,
    next_static_check: i64,
    build_id: Option<Option<String>>,
    torn_copies: u64,
}

impl AcrSource {
    /// Source for the real game: requires `acr.exe` to be running.
    pub fn new() -> Self {
        Self::with_process_check(true)
    }

    /// Source that trusts the mappings without checking for `acr.exe`
    /// (for the `tl-dev sim` game simulator).
    pub fn without_process_check() -> Self {
        Self::with_process_check(false)
    }

    fn with_process_check(check_process: bool) -> Self {
        Self {
            check_process,
            maps: None,
            last_ids: [None; 2],
            static_page: Static::new_zeroed(),
            last_static: Static::new_zeroed(),
            static_recorded: false,
            session_key: None,
            next_static_check: i64::MIN,
            build_id: None,
            torn_copies: 0,
        }
    }

    /// Copies during which the game was writing (retried).
    pub fn torn_copies(&self) -> u64 {
        self.torn_copies
    }

    fn maps(&self) -> &Maps {
        self.maps.as_ref().expect("source not attached")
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
    // FNV-1a over the identifying fields.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s
        .car_model
        .as_bytes()
        .iter()
        .chain(s.track.as_bytes())
        .chain(s.track_configuration.as_bytes())
    {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    Some(h)
}

/// Map the ACC status field to a phase.
///
/// ACR (verified on build 26756580) never fills `status`: it stays 0
/// (`AC_OFF`) even while driving. So "off" with a loaded stage (non-empty
/// static page) counts as live; the session tracker additionally requires the
/// physics counter to advance, which separates driving from pause and menus.
/// Real ACC-style values are still honoured in case a future build sets them.
fn phase(status: i32, stage_loaded: bool) -> Phase {
    match Status::from(status) {
        Status::Live => Phase::Live,
        Status::Pause => Phase::Paused,
        Status::Replay => Phase::Replay,
        Status::Off | Status::Unknown(_) if stage_loaded => Phase::Live,
        Status::Off | Status::Unknown(_) => Phase::Menu,
    }
}

impl GameSource for AcrSource {
    fn game_id(&self) -> &'static str {
        "acr"
    }

    fn pages(&self) -> &'static [PageDesc] {
        PAGES
    }

    fn attach(&mut self) -> io::Result<bool> {
        if self.check_process && find_process(PROCESS_NAME)?.is_none() {
            return Ok(false);
        }
        match Maps::open() {
            Ok(maps) => self.maps = Some(maps),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        }
        if self.build_id.is_none() {
            self.build_id = Some(crate::steam::find_build_id(STEAM_APP_ID));
        }
        self.last_ids = [None; 2];
        self.static_recorded = false;
        self.next_static_check = i64::MIN;
        Ok(true)
    }

    fn detach(&mut self) {
        self.maps = None;
        self.session_key = None;
    }

    fn is_attached(&self) -> bool {
        self.maps.is_some()
    }

    fn alive(&mut self) -> bool {
        // Our handle keeps the mapping alive after the game exits, so the
        // process is the only reliable signal.
        !self.check_process || find_process(PROCESS_NAME).map_or(true, |p| p.is_some())
    }

    fn observe(&mut self, now: i64) -> Observation {
        if now >= self.next_static_check {
            self.next_static_check = now + duration_to_qpc(STATIC_CHECK);
            self.refresh_static();
        }
        let maps = self.maps();
        Observation {
            phase: phase(maps.graphics.read_i32(4), self.session_key.is_some()),
            physics_counter: i64::from(maps.physics.read_i32(0)),
            session_key: self.session_key,
        }
    }

    fn read_if_changed(&mut self, page: u16, buf: &mut [u8]) -> bool {
        let maps = self.maps.as_ref().expect("source not attached");
        match page {
            PAGE_PHYSICS | PAGE_GRAPHICS => {
                let (map, slot) = if page == PAGE_PHYSICS {
                    (&maps.physics, 0)
                } else {
                    (&maps.graphics, 1)
                };
                let id = map.read_i32(0);
                if self.last_ids[slot] == Some(id) {
                    return false;
                }
                let outcome = map.copy_consistent(0, buf, MAX_RETRIES);
                self.torn_copies += u64::from(outcome.torn);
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
        let mut m = vec![
            (meta::GAME.to_string(), "acr".to_string()),
            (meta::LAYOUT.to_string(), LAYOUT.to_string()),
            (meta::CAR.to_string(), wstr(&s.car_model)),
            (meta::TRACK.to_string(), wstr(&s.track)),
            ("sm_version".to_string(), wstr(&s.sm_version)),
            ("ac_version".to_string(), wstr(&s.ac_version)),
        ];
        if let Some(Some(build)) = &self.build_id {
            m.push((meta::GAME_BUILD.to_string(), build.clone()));
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_car(car: &str, track: &str) -> Static {
        let mut s = Static::new_zeroed();
        for (d, c) in s.car_model.iter_mut().zip(car.encode_utf16()) {
            *d = c;
        }
        for (d, c) in s.track.iter_mut().zip(track.encode_utf16()) {
            *d = c;
        }
        s
    }

    #[test]
    fn status_off_with_loaded_stage_is_live() {
        assert_eq!(phase(0, true), Phase::Live);
        assert_eq!(phase(0, false), Phase::Menu);
        assert_eq!(phase(3, true), Phase::Paused);
        assert_eq!(phase(1, true), Phase::Replay);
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
