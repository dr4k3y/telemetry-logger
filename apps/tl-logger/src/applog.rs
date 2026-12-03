//! Small append-only log file for the tray app, which has no console.
//! Written only on state changes, never from the capture threads.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// Rotate to `logger.old.log` once the log grows past this size.
const MAX_LEN: u64 = 1 << 20;

pub struct AppLog {
    file: Option<File>,
    path: PathBuf,
}

impl AppLog {
    /// `%LOCALAPPDATA%\telemetry_logger\logger.log`.
    pub fn default_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("telemetry_logger")
            .join("logger.log")
    }

    /// Open (or create) the log. Logging is best effort: if the file cannot
    /// be opened, lines are silently discarded.
    pub fn open(path: PathBuf) -> Self {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LEN) {
            let _ = fs::rename(&path, path.with_extension("old.log"));
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self { file, path }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn line(&mut self, msg: &str) {
        let Some(f) = &mut self.file else { return };
        #[cfg(windows)]
        let stamp = {
            let t = tl_win::time::local_time();
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                t.year, t.month, t.day, t.hour, t.minute, t.second
            )
        };
        #[cfg(not(windows))]
        let stamp = String::new();
        let _ = writeln!(f, "{stamp} {msg}");
    }
}
