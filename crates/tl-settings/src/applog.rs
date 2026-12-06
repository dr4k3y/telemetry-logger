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
    /// Bytes in the current file.
    len: u64,
    max_len: u64,
}

impl AppLog {
    /// `%LOCALAPPDATA%\telemetry_logger\logger.log`.
    pub fn default_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("telemetry_logger")
            .join("logger.log")
    }

    /// `<name>.log` next to the logger's log (e.g. `overlay.log`).
    pub fn path_for(name: &str) -> PathBuf {
        Self::default_path().with_file_name(format!("{name}.log"))
    }

    /// Open (or create) the log. Logging is best effort: if the file cannot
    /// be opened, lines are silently discarded.
    pub fn open(path: PathBuf) -> Self {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let mut len = fs::metadata(&path).map_or(0, |m| m.len());
        if len > MAX_LEN {
            let _ = fs::rename(&path, path.with_extension("old.log"));
            len = 0;
        }
        let file = Self::create(&path);
        Self {
            file,
            path,
            len,
            max_len: MAX_LEN,
        }
    }

    fn create(path: &PathBuf) -> Option<File> {
        OpenOptions::new().create(true).append(true).open(path).ok()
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
        let text = format!(
            "{stamp} {msg}
"
        );
        if f.write_all(text.as_bytes()).is_ok() {
            self.len += text.len() as u64;
        }
        if self.len > self.max_len {
            // Close the file, keep it as the old log and start a new one.
            self.file = None;
            let _ = fs::rename(&self.path, self.path.with_extension("old.log"));
            self.file = Self::create(&self.path);
            self.len = 0;
        }
    }
}

/// Write panics to the log at `path` (the programs have no console, and a
/// release build aborts at once), then run the default handler.
pub fn log_panics(path: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        AppLog::open(path.clone()).line(&format!(
            "PANIC in thread {}: {info}",
            thread.name().unwrap_or("unnamed")
        ));
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_logs_sit_next_to_the_logger_log() {
        let p = AppLog::path_for("overlay");
        assert_eq!(p.file_name().unwrap(), "overlay.log");
        assert_eq!(p.parent(), AppLog::default_path().parent());
    }

    #[test]
    fn line_rotates_once_past_the_limit() {
        let dir = std::env::temp_dir().join(format!("tl_applog_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("t.log");
        let mut log = AppLog::open(path.clone());
        log.max_len = 100;
        for _ in 0..20 {
            log.line("0123456789 0123456789");
        }
        let old = fs::metadata(path.with_extension("old.log")).unwrap().len();
        let cur = fs::metadata(&path).unwrap().len();
        assert!(old > 100);
        assert!(cur <= 100 + 64);
        assert!(log.len <= 100);
        let _ = fs::remove_dir_all(&dir);
    }
}
