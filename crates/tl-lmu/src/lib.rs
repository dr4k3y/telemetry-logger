//! Le Mans Ultimate telemetry.
//!
//! LMU publishes its own shared memory interface, `LMU_Data` (see
//! [`layout`]). It may require Settings > Gameplay > Enable Plugins in the
//! game. The logger records the player's telemetry record (`TelemInfoV01`,
//! every update) and the session scoring with the player's scoring record
//! (`ScoringInfoV01` + `VehicleScoringInfoV01`, ~5 Hz); see [`source`] for
//! how it reads without ever blocking the game.

pub mod analysis;
pub mod channels;
pub mod classes;
pub mod laps;
pub mod layout;
#[cfg(windows)]
pub mod live;
#[cfg(windows)]
pub mod source;

pub use analysis::LmuDecoder;
#[cfg(windows)]
pub use live::LmuLive;
#[cfg(windows)]
pub use source::LmuSource;

/// Game id stored in recordings and used in file names.
pub const GAME_ID: &str = "lmu";

/// Layout identifier stored in recordings (decoder selection).
pub const LAYOUT: &str = "lmu-sm-1";

/// Page name of the player's telemetry record in recordings.
pub const TELEMETRY_PAGE: &str = "telemetry";

/// Page name of the session scoring and player scoring in recordings.
pub const SCORING_PAGE: &str = "scoring";

/// Executable name of Le Mans Ultimate.
pub const PROCESS_NAME: &str = "Le Mans Ultimate.exe";

/// Named event `LMU_Data_HoldEvent` of LMU's plugin.
pub const HOLD_EVENT: &str = "LMU_Data_HoldEvent";

/// Named event `LMU_Data_DataEvent` of LMU's plugin.
pub const DATA_EVENT: &str = "LMU_Data_DataEvent";

/// Steam app id of Le Mans Ultimate.
pub const STEAM_APP_ID: u32 = 2_399_420;

/// Mapping in which the `tl-dev lmu-sim` simulator publishes its process id.
pub const SIM_PID_MAPPING: &str = "Local\\tlsim_lmu_pid";

/// Which mapping name to use: the game's or the simulator's (so the
/// simulator can run next to the real game without being mixed up).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    Game,
    Simulator,
}

impl Names {
    pub const fn mapping(self) -> &'static str {
        match self {
            Names::Game => "LMU_Data",
            Names::Simulator => "Local\\tlsim_LMU_Data",
        }
    }
}

/// Decode a NUL-terminated 8-bit string (Latin-1 bytes kept as characters).
pub fn cstr(buf: &[u8]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    buf[..len]
        .iter()
        .map(|&b| char::from(b))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Name of a session number (`ScoringInfoV01::mSession`).
pub fn session_name(session: i32) -> &'static str {
    match session {
        0 => "test day",
        1..=4 => "practice",
        5..=8 => "qualifying",
        9 => "warm-up",
        10..=13 => "race",
        _ => "session",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cstr_stops_at_nul_and_trims() {
        assert_eq!(cstr(b"Monza\0junk"), "Monza");
        assert_eq!(cstr(b"  Car #23 \0"), "Car #23");
        assert_eq!(cstr(b"no terminator"), "no terminator");
        assert_eq!(cstr(b"\0"), "");
        // Latin-1 bytes become the matching characters.
        assert_eq!(cstr(b"Caf\xe9\0"), "Café");
    }

    #[test]
    fn session_names() {
        assert_eq!(session_name(0), "test day");
        assert_eq!(session_name(1), "practice");
        assert_eq!(session_name(4), "practice");
        assert_eq!(session_name(5), "qualifying");
        assert_eq!(session_name(9), "warm-up");
        assert_eq!(session_name(10), "race");
        assert_eq!(session_name(13), "race");
        assert_eq!(session_name(14), "session");
        assert_eq!(session_name(-1), "session");
    }

    #[test]
    fn simulator_names_are_in_the_local_namespace() {
        for name in [SIM_PID_MAPPING, Names::Simulator.mapping()] {
            assert!(name.starts_with("Local\\tlsim_"), "{name:?}");
            assert!(!name.contains(['\t', '\n']), "{name:?}");
        }
    }
}
