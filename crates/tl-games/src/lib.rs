//! The one place that knows every supported game.
//!
//! Each game lives in its own crate (`tl-acr`, later `tl-lmu`, ...) and
//! depends only on the shared crates (`tl-win`, `tl-format`, `tl-capture`,
//! `tl-analysis`), never on another game. The apps reach games only through
//! this registry, so adding or changing a game touches its crate and one
//! entry in [`GAMES`], nothing else.

use std::path::Path;

use anyhow::{Context, Result};
use tl_analysis::{Columns, GameDecoder, Recording};
#[cfg(windows)]
use tl_capture::{GameSource, Polling};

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
    /// Default polling while driving (`None`: the game signals new data and
    /// is not polled).
    #[cfg(windows)]
    pub polling: Option<Polling>,
}

pub static GAMES: &[Game] = &[
    Game {
        id: tl_acr::GAME_ID,
        name: "Assetto Corsa Rally",
        decoder: &tl_acr::analysis::DECODER,
        #[cfg(windows)]
        source: acr_source,
        #[cfg(windows)]
        polling: Some(tl_acr::source::DEFAULT_POLLING),
    },
    Game {
        id: tl_lmu::GAME_ID,
        name: "Le Mans Ultimate",
        decoder: &tl_lmu::analysis::DECODER,
        #[cfg(windows)]
        source: lmu_source,
        #[cfg(windows)]
        polling: Some(tl_lmu::source::DEFAULT_POLLING),
    },
];

#[cfg(windows)]
fn lmu_source(sim: bool) -> Option<Box<dyn GameSource>> {
    Some(Box::new(if sim {
        tl_lmu::LmuSource::simulated()
    } else {
        tl_lmu::LmuSource::new()
    }))
}

#[cfg(windows)]
fn acr_source(sim: bool) -> Option<Box<dyn GameSource>> {
    Some(Box::new(if sim {
        tl_acr::AcrSource::simulated()
    } else {
        tl_acr::AcrSource::new()
    }))
}

/// Game by id.
pub fn get(id: &str) -> Option<&'static Game> {
    GAMES.iter().find(|g| g.id == id)
}

/// Display name of a game id (the id itself if unknown).
pub fn name(id: &str) -> &str {
    get(id).map_or(id, |g| g.name)
}

/// Open a recording of any supported game and decode the channels named in
/// `preload` in the same pass.
pub fn open_recording(path: &Path, preload: &[String]) -> Result<(Recording, Columns)> {
    let id =
        tl_analysis::read_game(path).with_context(|| format!("cannot open {}", path.display()))?;
    let game = get(&id).with_context(|| {
        format!(
            "{}: recordings of game '{id}' are not supported",
            path.display()
        )
    })?;
    game.decoder.open(path, preload)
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

    #[cfg(windows)]
    #[test]
    fn sources_report_their_game() {
        for g in GAMES {
            if let Some(s) = (g.source)(true) {
                assert_eq!(s.game_id(), g.id);
            }
        }
    }
}
