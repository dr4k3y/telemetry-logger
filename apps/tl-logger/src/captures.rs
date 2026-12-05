//! One independent capture pipeline (sampler and writer threads) per enabled
//! game. Games never share a pipeline, so a change for one game cannot
//! affect recording another; a pipeline waiting for its game costs nothing
//! but a wake-up every 2 s.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tl_capture::status::Notify;
use tl_capture::{Capture, CaptureConfig, CaptureState, StatusSnapshot};
use tl_games::{GAMES, Game, TrimOutcome};
use tl_settings::Config;
use tl_settings::applog::AppLog;

pub struct Captures {
    list: Vec<(&'static Game, Capture)>,
}

impl Captures {
    /// Start a pipeline for every enabled game. `sim` records from the
    /// simulators instead (games without one are skipped). `adjust` may
    /// change each game's capture settings (e.g. a command-line folder).
    pub fn start(
        config: &Config,
        sim: bool,
        notify: Option<Notify>,
        adjust: impl Fn(&mut CaptureConfig),
    ) -> Result<Self> {
        let mut list = Vec::new();
        for game in GAMES.iter().filter(|g| config.game(g.id).enabled) {
            let Some(source) = (game.source)(sim) else {
                continue;
            };
            let mut cfg = config.capture_config(game);
            if config.game(game.id).discard_unfinished_runs && game.decoder.trims_runs() {
                cfg.after_finish = Some(discard_unfinished);
            }
            adjust(&mut cfg);
            let capture = Capture::start(source, cfg, notify.clone())
                .with_context(|| format!("cannot start capturing {}", game.name))?;
            capture.set_auto_record(config.capture.auto_record);
            list.push((game, capture));
        }
        Ok(Self { list })
    }

    /// Games being watched.
    pub fn games(&self) -> impl Iterator<Item = &'static Game> + '_ {
        self.list.iter().map(|(g, _)| *g)
    }

    /// Names of the games being watched.
    pub fn game_names(&self) -> Vec<&'static str> {
        self.games().map(|g| g.name).collect()
    }

    /// Status of every pipeline.
    pub fn statuses(&self) -> Vec<(&'static Game, StatusSnapshot)> {
        self.list.iter().map(|(g, c)| (*g, c.status())).collect()
    }

    pub fn set_auto_record(&self, on: bool) {
        for (_, c) in &self.list {
            c.set_auto_record(on);
        }
    }

    /// New output settings; apply from each game's next recording.
    pub fn set_output(&self, config: &Config, folder: Option<PathBuf>) {
        for (g, c) in &self.list {
            let mut out = config.capture_config(g).output;
            if let Some(f) = &folder {
                out.dir = f.clone();
            }
            c.set_output(out);
        }
    }

    /// Stop every pipeline (recordings are finished) and return the final statuses.
    pub fn shutdown(self) -> Vec<(&'static Game, StatusSnapshot)> {
        self.list
            .into_iter()
            .map(|(g, c)| (g, c.shutdown()))
            .collect()
    }
}

/// Remove the unfinished runs from a saved recording, and log what changed.
fn discard_unfinished(path: &Path, zstd_level: i32) {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let msg = match tl_games::trim_recording(path, zstd_level) {
        Ok(TrimOutcome::Unchanged) => return,
        Ok(TrimOutcome::Trimmed { kept, removed }) => {
            format!("trimmed {name}: kept {kept} finished runs, removed {removed} unfinished")
        }
        Ok(TrimOutcome::Deleted) => format!("deleted {name}: no finished run"),
        Err(e) => format!("cannot trim {name}: {e:#}"),
    };
    AppLog::open(AppLog::default_path()).line(&msg);
}

/// The status that matters most for a single icon or line: a recording
/// game, else a running game, else any.
pub fn most_relevant<'a>(
    statuses: &'a [(&'static Game, StatusSnapshot)],
) -> Option<&'a (&'static Game, StatusSnapshot)> {
    let rank = |s: &StatusSnapshot| match s.state {
        CaptureState::Recording => 3,
        CaptureState::Attached => 2,
        CaptureState::Waiting => 1,
        CaptureState::Stopped => 0,
    };
    statuses.iter().max_by_key(|(_, s)| rank(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: CaptureState) -> StatusSnapshot {
        StatusSnapshot {
            state,
            ..StatusSnapshot::default()
        }
    }

    #[test]
    fn recording_beats_running_beats_waiting() {
        let (acr, lmu) = (tl_games::get("acr").unwrap(), tl_games::get("lmu").unwrap());
        assert!(most_relevant(&[]).is_none());
        let all = [
            (acr, status(CaptureState::Waiting)),
            (lmu, status(CaptureState::Attached)),
        ];
        assert_eq!(most_relevant(&all).unwrap().0.id, "lmu");
        let all = [
            (acr, status(CaptureState::Recording)),
            (lmu, status(CaptureState::Attached)),
        ];
        assert_eq!(most_relevant(&all).unwrap().0.id, "acr");
    }
}
