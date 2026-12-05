//! `config.toml`: user settings, stored in `%APPDATA%\telemetry_logger\`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tl_capture::{CaptureConfig, OutputConfig, Polling};
use tl_games::Game;

use crate::overlay_config::OverlaysSection;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub output: OutputSection,
    pub capture: CaptureSection,
    /// Per-game settings by game id (`[games.acr]`); missing games use defaults.
    pub games: BTreeMap<String, GameSection>,
    /// In-game overlays (`[overlays.delta]`).
    pub overlays: OverlaysSection,
}

/// Settings of one game. Unset values use the game's own defaults, so
/// improved defaults in a new version apply unless the user changed them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSection {
    /// Watch for this game and record it.
    pub enabled: bool,
    /// Polling period while driving, in microseconds (polled games only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_period_us: Option<u64>,
    /// Sleep after a new physics step, in microseconds (polled games only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_after_frame_us: Option<u64>,
    /// Record the game's fastest page at most this many times per second
    /// (0 = every frame; unset = the game's default).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_rate_hz: Option<u32>,
    /// Remove unfinished runs from a recording when it ends; delete it if none
    /// finished (games whose decoder `trims_runs`).
    pub discard_unfinished_runs: bool,
}

impl Default for GameSection {
    fn default() -> Self {
        Self {
            enabled: true,
            poll_period_us: None,
            poll_after_frame_us: None,
            record_rate_hz: None,
            discard_unfinished_runs: false,
        }
    }
}

/// Allowed polling values in microseconds.
pub const POLL_US_RANGE: std::ops::RangeInclusive<u64> = 100..=20_000;

/// Allowed zstd compression levels (the viewer's slider uses the same range).
pub const ZSTD_LEVEL_RANGE: std::ops::RangeInclusive<i32> = 1..=19;

/// Bytes per gibibyte, as a float for the free-space settings.
const GIB: f64 = (1u64 << 30) as f64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSection {
    /// Folder for recordings (default: Documents\TelemetryLogger).
    pub dir: PathBuf,
    /// Separate subfolder per game (ACR\, LMU\, ...).
    pub per_game_subfolders: bool,
    /// File name template: {date}, {time}, {game}, {car}, {track}.
    pub file_name_template: String,
    /// Warn when the output drive has less free space than this.
    pub min_free_gb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureSection {
    /// Record automatically when driving.
    pub auto_record: bool,
    /// Old location of the ACR polling settings (before `[games.acr]`);
    /// moved there when the file is loaded.
    #[serde(skip_serializing)]
    pub poll_period_us: Option<u64>,
    #[serde(skip_serializing)]
    pub poll_after_frame_us: Option<u64>,
    /// zstd compression level (1 = fastest).
    pub zstd_level: i32,
    /// Stop after this many seconds in the menu.
    pub menu_grace_s: u64,
    /// Stop after this many seconds paused or inactive.
    pub idle_timeout_s: u64,
}

impl Default for OutputSection {
    fn default() -> Self {
        let d = OutputConfig::default();
        Self {
            dir: d.dir,
            per_game_subfolders: d.per_game_subfolders,
            file_name_template: d.file_name_template,
            min_free_gb: d.min_free_bytes as f64 / GIB,
        }
    }
}

impl Default for CaptureSection {
    fn default() -> Self {
        let d = CaptureConfig::default();
        Self {
            auto_record: true,
            poll_period_us: None,
            poll_after_frame_us: None,
            zstd_level: d.zstd_level,
            menu_grace_s: d.menu_grace.as_secs(),
            idle_timeout_s: d.idle_timeout.as_secs(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("telemetry_logger")
            .join("config.toml")
    }

    /// Load the config; a missing file yields the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let mut c: Self = toml::from_str(&text)
                    .with_context(|| format!("invalid config {}", path.display()))?;
                c.migrate();
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Load the file, change it with `f` and save it. Other settings in the
    /// file are kept as they are.
    pub fn edit(path: &Path, f: impl FnOnce(&mut Config)) -> Result<()> {
        let mut c = Self::load(path)?;
        f(&mut c);
        c.save(path)
    }

    /// Move settings from where older versions kept them.
    fn migrate(&mut self) {
        let old = (
            self.capture.poll_period_us.take(),
            self.capture.poll_after_frame_us.take(),
        );
        if old != (None, None) {
            let acr = self.games.entry("acr".into()).or_default();
            acr.poll_period_us = acr.poll_period_us.or(old.0);
            acr.poll_after_frame_us = acr.poll_after_frame_us.or(old.1);
        }
    }

    /// Settings of a game (defaults if the file has none).
    pub fn game(&self, id: &str) -> GameSection {
        self.games.get(id).cloned().unwrap_or_default()
    }

    /// Effective polling of a polled game (configured values or its defaults).
    pub fn polling(&self, game: &Game) -> Option<Polling> {
        let d = game.polling?;
        let s = self.game(game.id);
        let us = |v: Option<u64>, d: Duration| {
            v.map_or(d, |v| {
                Duration::from_micros(v.clamp(*POLL_US_RANGE.start(), *POLL_US_RANGE.end()))
            })
        };
        Some(Polling {
            period: us(s.poll_period_us, d.period),
            after_step: us(s.poll_after_frame_us, d.after_step),
        })
    }

    /// Pages of a game recorded at a reduced rate (page name, frames per second).
    pub fn record_rates(&self, game: &Game) -> Vec<(&'static str, u32)> {
        game.record_rate
            .and_then(|r| Some((r.page, r.effective(self.game(game.id).record_rate_hz)?)))
            .into_iter()
            .collect()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        // Write a temporary file and rename it over the old one: the logger
        // and the viewer never read a half-written file, and a crash keeps
        // the previous settings.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("cannot write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot replace {}", path.display())
        })
    }

    pub fn output_config(&self) -> OutputConfig {
        OutputConfig {
            dir: self.output.dir.clone(),
            per_game_subfolders: self.output.per_game_subfolders,
            file_name_template: self.output.file_name_template.clone(),
            min_free_bytes: (self.output.min_free_gb.max(0.0) * GIB) as u64,
            ..OutputConfig::default()
        }
    }

    /// Capture settings for one game.
    pub fn capture_config(&self, game: &Game) -> CaptureConfig {
        CaptureConfig {
            polling: self.polling(game).unwrap_or_default(),
            zstd_level: self
                .capture
                .zstd_level
                .clamp(*ZSTD_LEVEL_RANGE.start(), *ZSTD_LEVEL_RANGE.end()),
            record_rates: self.record_rates(game),
            menu_grace: Duration::from_secs(self.capture.menu_grace_s),
            idle_timeout: Duration::from_secs(self.capture.idle_timeout_s),
            output: self.output_config(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            ..CaptureConfig::default()
        }
    }

    /// Settings that need new pipelines: capture timing and compression, and
    /// the per-game settings (all but `auto_record` and the output).
    pub fn pipeline_params(&self) -> (CaptureSection, Vec<GameSection>) {
        let capture = CaptureSection {
            auto_record: true,
            ..self.capture.clone()
        };
        let games = tl_games::GAMES.iter().map(|g| self.game(g.id)).collect();
        (capture, games)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_uses_defaults_for_the_rest() {
        let c: Config = toml::from_str("[output]\ndir = 'D:\\\\Telemetry'\n").unwrap();
        assert_eq!(c.output.dir, PathBuf::from(r"D:\Telemetry"));
        assert_eq!(c.capture, CaptureSection::default());
        assert!(c.output.per_game_subfolders);
    }

    #[test]
    fn save_and_load_round_trip() {
        let path =
            std::env::temp_dir().join(format!("tl-logger-config-{}.toml", std::process::id()));
        let mut c = Config::default();
        c.output.dir = PathBuf::from(r"E:\Recordings");
        c.capture.zstd_level = 3;
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        // Saving again replaces the file and leaves no temporary file behind.
        c.capture.zstd_level = 4;
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        assert!(!path.with_extension("toml.tmp").exists());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn old_polling_keys_move_to_acr() {
        let path =
            std::env::temp_dir().join(format!("tl-logger-config-old-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "[capture]
poll_period_us = 500
poll_after_frame_us = 1000
zstd_level = 2
",
        )
        .unwrap();
        let c = Config::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(c.capture.zstd_level, 2);
        assert_eq!(c.capture.poll_period_us, None);
        let acr = c.game("acr");
        assert_eq!(
            (acr.poll_period_us, acr.poll_after_frame_us),
            (Some(500), Some(1000))
        );
        let p = c.polling(tl_games::get("acr").unwrap()).unwrap();
        assert_eq!(p.period, Duration::from_micros(500));
        // Saved without the old keys.
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            !text.contains(
                "[capture]
poll"
            ),
            "{text}"
        );
        assert!(text.contains("[games.acr]"), "{text}");
    }

    #[test]
    fn record_rates_follow_the_game_defaults() {
        let acr = tl_games::get("acr").unwrap();
        let mut c = Config::default();
        assert_eq!(c.record_rates(acr), vec![("physics", 107)]);
        c.games.entry("acr".into()).or_default().record_rate_hz = Some(0);
        assert!(c.record_rates(acr).is_empty());
        c.games.entry("acr".into()).or_default().record_rate_hz = Some(54);
        assert_eq!(c.record_rates(acr), vec![("physics", 54)]);
        let text = toml::to_string(&c).unwrap();
        assert!(text.contains("record_rate_hz = 54"));
        // LMU records every frame unless asked otherwise.
        let lmu = tl_games::get("lmu").unwrap();
        assert!(c.record_rates(lmu).is_empty());
        c.games.entry("lmu".into()).or_default().record_rate_hz = Some(50);
        assert_eq!(c.record_rates(lmu), vec![("telemetry", 50)]);
    }

    #[test]
    fn discard_unfinished_runs_is_off_for_old_files() {
        let c: Config = toml::from_str("[games.acr]\npoll_period_us = 500\n").unwrap();
        assert!(!c.game("acr").discard_unfinished_runs);
        assert!(!c.game("lmu").discard_unfinished_runs);
    }

    #[test]
    fn discard_unfinished_runs_is_a_pipeline_setting() {
        let a = Config::default();
        let mut b = a.clone();
        b.games
            .entry("acr".into())
            .or_default()
            .discard_unfinished_runs = true;
        assert!(a.pipeline_params() != b.pipeline_params());
    }

    #[test]
    fn games_default_to_their_own_polling() {
        let c = Config::default();
        for g in tl_games::GAMES {
            assert!(c.game(g.id).enabled);
            assert_eq!(c.polling(g), g.polling);
        }
    }

    #[test]
    fn auto_record_and_output_do_not_restart_capture() {
        let a = Config::default();
        let mut b = a.clone();
        b.capture.auto_record = !a.capture.auto_record;
        b.output.dir = "elsewhere".into();
        assert!(a.pipeline_params() == b.pipeline_params());
        b.overlays.delta.enabled = true;
        b.overlays.delta.placement.scale = 2.0;
        assert!(a.pipeline_params() == b.pipeline_params(), "overlays");
        b.capture.zstd_level = 5;
        assert!(a.pipeline_params() != b.pipeline_params());
    }

    #[test]
    fn missing_file_is_default() {
        let c = Config::load(Path::new(r"Z:\definitely\missing\config.toml")).unwrap();
        assert_eq!(c, Config::default());
    }
}
