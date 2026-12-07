//! The one place that knows every supported game.
//!
//! Each game lives in its own crate (`tl-acr`, `tl-lmu`, ...) and depends
//! only on the shared crates (`tl-win`, `tl-format`, `tl-capture`,
//! `tl-analysis`, `tl-live`), never on another game. The apps reach games
//! only through this registry, so adding or changing a game touches its
//! crate and one entry in [`GAMES`], nothing else.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tl_analysis::{Columns, GameDecoder, Recording};
pub use tl_analysis::{RecordingSummary, RunTime, TrimOutcome};
#[cfg(windows)]
use tl_capture::{GameSource, Polling};
#[cfg(windows)]
use tl_live::LiveSource;

/// A supported game.
pub struct Game {
    /// Id stored in recordings and used for folders and settings (`acr`).
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Reads this game's recordings.
    pub decoder: &'static dyn GameDecoder,
    /// Capture source for the game, or for its simulator (`sim`); `None`
    /// when the game has no simulator.
    #[cfg(windows)]
    pub source: fn(sim: bool) -> Option<Box<dyn GameSource>>,
    /// Live timing for the overlay, from the game or its simulator (`sim`);
    /// `None` when the game has none.
    #[cfg(windows)]
    pub live: fn(sim: bool) -> Option<Box<dyn LiveSource>>,
    /// Default polling while driving (`None`: the game signals new data and
    /// is not polled).
    #[cfg(windows)]
    pub polling: Option<Polling>,
    /// The page that may be recorded at a lower rate than the game
    /// publishes it, to make recordings smaller.
    pub record_rate: Option<RecordRate>,
}

/// Choices for recording a game's fastest page at a reduced rate. Skipped
/// frames are simply not stored; the kept ones stay raw game frames.
#[derive(Debug, Clone, Copy)]
pub struct RecordRate {
    /// Page name (`physics`).
    pub page: &'static str,
    /// Rate the game publishes the page at (frames per second, measured).
    pub native_hz: u32,
    /// Default recording rate (0: every frame).
    pub default_hz: u32,
    /// Lower rates offered in the settings (the full rate is always offered).
    pub choices: &'static [u32],
}

impl RecordRate {
    /// Rate to record at for a configured value (`None`: the default; 0 or
    /// the game's own rate or more: every frame). Returns `None` for every frame.
    pub fn effective(&self, configured: Option<u32>) -> Option<u32> {
        let hz = configured.unwrap_or(self.default_hz);
        (hz > 0 && hz < self.native_hz).then_some(hz)
    }
}

pub static GAMES: &[Game] = &[
    Game {
        id: tl_acr::GAME_ID,
        name: "Assetto Corsa Rally",
        decoder: &tl_acr::analysis::DECODER,
        #[cfg(windows)]
        source: |sim| {
            Some(Box::new(pick(
                sim,
                tl_acr::AcrSource::simulated,
                tl_acr::AcrSource::new,
            )))
        },
        #[cfg(windows)]
        live: |sim| {
            Some(Box::new(pick(
                sim,
                tl_acr::AcrLive::simulated,
                tl_acr::AcrLive::new,
            )))
        },
        #[cfg(windows)]
        polling: Some(tl_acr::source::DEFAULT_POLLING),
        // Physics runs at ~322 Hz. A third of it keeps driver inputs, speed,
        // rpm and suspension travel within 0.5 % of the full rate and makes
        // recordings ~60 % smaller; accelerations and wheel loads lose detail.
        record_rate: Some(RecordRate {
            page: tl_acr::Page::Physics.name(),
            native_hz: 322,
            default_hz: 107,
            choices: &[161, 107, 80, 54],
        }),
    },
    Game {
        id: tl_lmu::GAME_ID,
        name: "Le Mans Ultimate",
        decoder: &tl_lmu::analysis::DECODER,
        #[cfg(windows)]
        source: |sim| {
            Some(Box::new(pick(
                sim,
                tl_lmu::LmuSource::simulated,
                tl_lmu::LmuSource::new,
            )))
        },
        #[cfg(windows)]
        live: |sim| {
            Some(Box::new(pick(
                sim,
                tl_lmu::LmuLive::simulated,
                tl_lmu::LmuLive::new,
            )))
        },
        #[cfg(windows)]
        polling: Some(tl_lmu::source::DEFAULT_POLLING),
        // Telemetry comes at only ~100 Hz, about the spacing of ACR at
        // 107 Hz: every frame gives the accuracy ACR has by default. Already
        // 50 Hz has 4x the error in vertical acceleration and suspension travel.
        record_rate: Some(RecordRate {
            page: tl_lmu::TELEMETRY_PAGE,
            native_hz: 100,
            default_hz: 0,
            choices: &[50, 33, 25],
        }),
    },
];

/// Picks the simulator constructor or the real one, for the `source` and
/// `live` entries of [`GAMES`].
#[cfg(windows)]
fn pick<T>(sim: bool, simulated: fn() -> T, real: fn() -> T) -> T {
    if sim { simulated() } else { real() }
}

/// Game by id.
pub fn get(id: &str) -> Option<&'static Game> {
    GAMES.iter().find(|g| g.id == id)
}

/// Display name of a game id (the id itself if unknown).
pub fn name(id: &str) -> &str {
    get(id).map_or(id, |g| g.name)
}

/// Recordings in the per-game subfolders of `dir` (`ACR`, `LMU`, ...; the
/// names the logger writes to), not in other or deeper folders. With
/// `include_root`, also those in `dir` itself (saved with
/// `per_game_subfolders = false`).
pub fn find_recordings(dir: &Path, include_root: bool) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut out = if include_root {
        tl_analysis::find_recordings(dir, 0)
    } else {
        Vec::new()
    };
    for g in GAMES {
        out.extend(tl_analysis::find_recordings(
            &dir.join(tl_capture::output::game_folder(g.id)),
            0,
        ));
    }
    out
}

/// Open a recording of any supported game and decode the channels named in
/// `preload` in the same pass.
pub fn open_recording(path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
    game_of(path)?.decoder.open(path, preload)
}

/// Summary of a recording of any supported game (see
/// [`GameDecoder::summarize`]).
pub fn summarize_recording(path: &Path) -> Result<RecordingSummary> {
    game_of(path)?.decoder.summarize(path)
}

/// Car classes of a game in display order (empty for an unknown game).
pub fn car_classes(game: &str) -> &'static [&'static str] {
    get(game).map_or(&[], |g| g.decoder.car_classes())
}

/// Version of a game's run splitting rules (1 for an unknown game).
pub fn runs_version(game: &str) -> u32 {
    get(game).map_or(1, |g| g.decoder.runs_version())
}

/// Trim a recording of any supported game (see [`tl_analysis::trim_file`]).
pub fn trim_recording(path: &Path, zstd_level: i32) -> Result<tl_analysis::TrimOutcome> {
    tl_analysis::trim_file(path, game_of(path)?.decoder, zstd_level)
}

/// The supported game a recording belongs to.
pub fn game_of(path: &Path) -> Result<&'static Game> {
    let id =
        tl_analysis::read_game(path).with_context(|| format!("cannot open {}", path.display()))?;
    get(&id).with_context(|| {
        format!(
            "{}: recordings of game '{id}' are not supported",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_consistent() {
        for (i, g) in GAMES.iter().enumerate() {
            assert_eq!(g.decoder.game_id(), g.id, "decoder of {}", g.id);
            assert!(
                GAMES[..i].iter().all(|o| o.id != g.id),
                "duplicate id {}",
                g.id
            );
            assert!(!g.decoder.default_channels().is_empty());
        }
        assert_eq!(name("acr"), "Assetto Corsa Rally");
        assert_eq!(name("lmu"), "Le Mans Ultimate");
        assert_eq!(name("xyz"), "xyz");
    }

    #[test]
    fn finds_recordings_saved_without_game_subfolders() {
        let root = std::env::temp_dir().join(format!("tl-games-flat-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("flat.tlr"), b"").unwrap();
        let with_root = find_recordings(&root, true);
        let without_root = find_recordings(&root, false);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(with_root.len(), 1, "per_game_subfolders = false");
        assert!(without_root.is_empty());
    }

    #[test]
    fn finds_recordings_in_game_subfolders_and_optionally_the_root() {
        let root = std::env::temp_dir().join(format!("tl-games-find-{}", std::process::id()));
        for rel in [
            "x.tlr",
            "ACR/a.tlr",
            "LMU/b.tlr",
            "ACR/deep/c.tlr",
            "Other/d.tlr",
        ] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"").unwrap();
        }
        let names_of = |include_root| -> Vec<String> {
            let mut names: Vec<String> = find_recordings(&root, include_root)
                .into_iter()
                .filter_map(|(p, _)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect();
            names.sort();
            names
        };
        let (with_root, without_root) = (names_of(true), names_of(false));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(with_root, ["a.tlr", "b.tlr", "x.tlr"]);
        assert_eq!(without_root, ["a.tlr", "b.tlr"]);
    }

    #[test]
    fn record_rate_effective() {
        let r = RecordRate {
            page: "test",
            native_hz: 100,
            default_hz: 40,
            choices: &[],
        };
        assert_eq!(r.effective(None), Some(40));
        assert_eq!(r.effective(Some(0)), None);
        assert_eq!(r.effective(Some(50)), Some(50));
        assert_eq!(r.effective(Some(100)), None);
        assert_eq!(r.effective(Some(200)), None);

        let every_frame = RecordRate { default_hz: 0, ..r };
        assert_eq!(every_frame.effective(None), None);
    }

    #[cfg(windows)]
    #[test]
    fn sources_report_their_game() {
        for g in GAMES {
            if let Some(s) = (g.source)(true) {
                assert_eq!(s.game_id(), g.id);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn live_sources_report_their_game() {
        for g in GAMES {
            if let Some(s) = (g.live)(true) {
                assert_eq!(s.game_id(), g.id);
            }
        }
    }
}
