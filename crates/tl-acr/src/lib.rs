//! Assetto Corsa Rally telemetry.
//!
//! ACR publishes shared memory using the Assetto Corsa Competizione 1.8 layout
//! under the same names as AC1/ACC (`Local\acpmf_*`), so the game must be
//! identified by its process ([`PROCESS_NAME`]), not by the mapping name.
//!
//! Known ACR quirks (see `docs/acr-shared-memory.md`):
//! - temperatures are in Kelvin,
//! - the graphics page is mostly empty: `status` stays 0 even while driving
//!   and `i_current_time` is 0 (only the `current_time` string is filled),
//! - `wheel_load` is populated, `camber_rad`, `ride_height`, `tyre_temp_i/m/o` are not,
//! - the static page is all zeros until a stage is loaded.

pub mod analysis;
pub mod cars;
pub mod channels;
pub mod field;
pub mod layout;
#[cfg(windows)]
pub mod live;
pub mod runs;
#[cfg(windows)]
pub mod source;

pub use analysis::AcrDecoder;
pub use channels::page_channels;
pub use field::{FieldDesc, FieldKind};
pub use layout::{Graphics, Physics, Static};
#[cfg(windows)]
pub use live::AcrLive;
#[cfg(windows)]
pub use source::AcrSource;

/// Game id stored in recordings and used in file names.
pub const GAME_ID: &str = "acr";

/// Layout identifier stored in recordings (decoder selection).
pub const LAYOUT: &str = "acc-1.8";

/// Executable name of Assetto Corsa Rally.
pub const PROCESS_NAME: &str = "acr.exe";

/// Executables of other games that create the same mappings. If one of them
/// is running, `Local\acpmf_*` may not belong to ACR.
pub const CONFLICTING_PROCESSES: &[&str] = &["acs.exe", "AC2-Win64-Shipping.exe"];

/// Mapping in which the `tl-dev sim` simulator publishes its process id, so
/// the logger can notice when the simulator exits (like it does for the game).
pub const SIM_PID_MAPPING: &str = "Local\\tlsim_acpmf_pid";

/// Steam app id of Assetto Corsa Rally (for reading the build id from `appmanifest_<id>.acf`).
pub const STEAM_APP_ID: u32 = 3_917_090;

/// Shared memory page of the ACC-style interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Physics,
    Graphics,
    Static,
}

/// Which set of shared memory names to use. The simulator has its own names,
/// so it can run next to the real game and the two never get mixed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    Game,
    Simulator,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Physics, Page::Graphics, Page::Static];

    /// Mapping name for the game or for the `tl-dev sim` simulator.
    pub const fn mapping_name_for(self, names: Names) -> &'static str {
        match (names, self) {
            (Names::Game, Page::Physics) => "Local\\acpmf_physics",
            (Names::Game, Page::Graphics) => "Local\\acpmf_graphics",
            (Names::Game, Page::Static) => "Local\\acpmf_static",
            (Names::Simulator, Page::Physics) => "Local\\tlsim_acpmf_physics",
            (Names::Simulator, Page::Graphics) => "Local\\tlsim_acpmf_graphics",
            (Names::Simulator, Page::Static) => "Local\\tlsim_acpmf_static",
        }
    }

    /// Size of the page in bytes.
    pub const fn size(self) -> usize {
        match self {
            Page::Physics => size_of::<Physics>(),
            Page::Graphics => size_of::<Graphics>(),
            Page::Static => size_of::<Static>(),
        }
    }

    /// Byte offset of the `packetId` counter, if the page has one.
    pub const fn packet_id_offset(self) -> Option<usize> {
        match self {
            Page::Physics | Page::Graphics => Some(0),
            Page::Static => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Page::Physics => "physics",
            Page::Graphics => "graphics",
            Page::Static => "static",
        }
    }

    pub fn fields(self) -> &'static [FieldDesc] {
        match self {
            Page::Physics => Physics::FIELDS,
            Page::Graphics => Graphics::FIELDS,
            Page::Static => Static::FIELDS,
        }
    }
}

/// Game status (`Graphics::status`), `ACC_STATUS` in the ACC SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Off,
    Replay,
    Live,
    Pause,
    Unknown(i32),
}

impl From<i32> for Status {
    fn from(v: i32) -> Self {
        match v {
            0 => Status::Off,
            1 => Status::Replay,
            2 => Status::Live,
            3 => Status::Pause,
            other => Status::Unknown(other),
        }
    }
}

/// Decode a NUL-terminated UTF-16 (`wchar_t`) buffer.
pub fn wstr(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Read UTF-16 units from raw little-endian bytes, two bytes per unit. A
/// trailing odd byte is ignored.
pub fn utf16_units(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
}

/// Write `text` into a UTF-16 buffer, one unit per character, for tests.
#[cfg(test)]
pub(crate) fn fill_utf16(dst: &mut [u16], text: &str) {
    for (d, c) in dst.iter_mut().zip(text.encode_utf16()) {
        *d = c;
    }
}

/// Convert a temperature reported by ACR (Kelvin) to degrees Celsius.
#[inline]
pub fn kelvin_to_celsius(k: f32) -> f32 {
    k - tl_analysis::units::ZERO_CELSIUS_K as f32
}
