//! `config.toml`: user settings, stored in `%APPDATA%\telemetry_logger\`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tl_capture::{CaptureConfig, OutputConfig};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub output: OutputSection,
    pub capture: CaptureSection,
}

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
    /// Polling period while recording, in microseconds.
    pub poll_period_us: u64,
    /// Sleep after a new physics step, in microseconds.
    pub poll_after_frame_us: u64,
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
            min_free_gb: d.min_free_bytes as f64 / (1u64 << 30) as f64,
        }
    }
}

impl Default for CaptureSection {
    fn default() -> Self {
        let d = CaptureConfig::default();
        Self {
            auto_record: true,
            poll_period_us: d.poll_period.as_micros() as u64,
            poll_after_frame_us: d.poll_after_frame.as_micros() as u64,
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
                toml::from_str(&text).with_context(|| format!("invalid config {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "used by the tray UI (stage 4)"))]
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn output_config(&self) -> OutputConfig {
        OutputConfig {
            dir: self.output.dir.clone(),
            per_game_subfolders: self.output.per_game_subfolders,
            file_name_template: self.output.file_name_template.clone(),
            min_free_bytes: (self.output.min_free_gb.max(0.0) * (1u64 << 30) as f64) as u64,
            ..OutputConfig::default()
        }
    }

    pub fn capture_config(&self) -> CaptureConfig {
        CaptureConfig {
            poll_period: Duration::from_micros(self.capture.poll_period_us.clamp(100, 20_000)),
            poll_after_frame: Duration::from_micros(
                self.capture.poll_after_frame_us.clamp(100, 20_000),
            ),
            zstd_level: self.capture.zstd_level.clamp(1, 19),
            menu_grace: Duration::from_secs(self.capture.menu_grace_s),
            idle_timeout: Duration::from_secs(self.capture.idle_timeout_s),
            output: self.output_config(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            ..CaptureConfig::default()
        }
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
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_file_is_default() {
        let c = Config::load(Path::new(r"Z:\definitely\missing\config.toml")).unwrap();
        assert_eq!(c, Config::default());
    }
}
