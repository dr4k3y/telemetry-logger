//! Finding recordings on disk.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::summaries::FileKey;

/// A file dialog for telemetry recordings, starting in `dir` if given.
pub(crate) fn tlr_dialog(dir: Option<PathBuf>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new().add_filter("Telemetry recording", &["tlr"]);
    match dir {
        Some(d) => dialog.set_directory(d),
        None => dialog,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileEntry {
    pub path: PathBuf,
    /// Game id from the file header (`None` if unreadable).
    pub game: Option<String>,
    /// Game and stage from the file header (`None` if unreadable or unnamed).
    pub stage: Option<String>,
    /// Track and car from the file header (empty if unreadable or missing).
    pub track: String,
    pub car: String,
    /// Wall-clock start from the file header, ms since the Unix epoch (0 if unreadable).
    pub start_unix_ms: i64,
    /// File size in bytes and last change, ms since the Unix epoch.
    pub size: u64,
    pub mtime_ms: i64,
}

impl FileEntry {
    /// What decides whether a cached summary of this file is still valid.
    pub fn key(&self) -> FileKey {
        FileKey {
            path: self.path.clone(),
            size: self.size,
            mtime_ms: self.mtime_ms,
        }
    }
}

/// Milliseconds since the Unix epoch (0 before it).
pub fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The folder to list for `dir`, and the game to show: the logger keeps each
/// game in a subfolder named after it (`ACR`, `LMU`), so picking one of those
/// lists the recordings folder above it with that game selected.
pub fn root_and_game(dir: &Path) -> (PathBuf, Option<&'static str>) {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    let game = tl_games::GAMES.iter().find(|g| {
        name.as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&tl_capture::output::game_folder(g.id)))
    });
    match (game, dir.parent()) {
        (Some(g), Some(parent)) if !parent.as_os_str().is_empty() => {
            (parent.to_path_buf(), Some(g.id))
        }
        _ => (dir.to_path_buf(), None),
    }
}

/// Whether `f` is shown with the game filter `game` (`None`: all games).
pub fn matches_game(f: &FileEntry, game: Option<&str>) -> bool {
    game.is_none_or(|g| f.game.as_deref() == Some(g))
}

/// Recordings folder configured in the logger (falls back to its default).
pub fn logger_output_dir() -> PathBuf {
    configured_dir(&tl_settings::Config::default_path())
        .unwrap_or_else(|| tl_settings::Config::default().output.dir)
}

/// The folder typed in a settings field, or `saved` when the field is empty.
pub fn typed_or_saved_dir(typed: &str, saved: &Path) -> PathBuf {
    let typed = PathBuf::from(typed.trim());
    if typed.as_os_str().is_empty() {
        saved.to_path_buf()
    } else {
        typed
    }
}

/// The recordings folder from the settings file at `path`, when the file
/// loads and the folder exists.
pub fn existing_configured_dir(path: &Path) -> Option<PathBuf> {
    configured_dir(path).filter(|d| d.is_dir())
}

/// The recordings folder from the settings file at `path`, when it loads.
fn configured_dir(path: &Path) -> Option<PathBuf> {
    tl_settings::Config::load(path).ok().map(|c| c.output.dir)
}

/// `.tlr` files in the game subfolders of `dir` (`ACR`, `LMU`), newest first.
pub fn list(dir: &Path) -> Vec<FileEntry> {
    let mut found: Vec<(SystemTime, PathBuf, u64)> = tl_games::find_recordings(dir, true)
        .into_iter()
        .map(|(path, meta)| {
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            (modified, path, meta.len())
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .map(|(modified, path, len)| {
            let info = tl_analysis::read_info(&path);
            let mut entry = FileEntry {
                size: len,
                mtime_ms: unix_ms(modified),
                path,
                ..FileEntry::default()
            };
            if let Some(info) = info {
                entry.game = Some(info.game);
                entry.stage = info.stage;
                entry.track = info.track;
                entry.car = info.car;
                entry.start_unix_ms = info.start_unix_ms;
            }
            entry
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_subfolders_select_the_game() {
        let root = Path::new(r"D:\Telemetry");
        assert_eq!(
            root_and_game(&root.join("ACR")),
            (root.to_path_buf(), Some("acr"))
        );
        assert_eq!(
            root_and_game(&root.join("lmu")),
            (root.to_path_buf(), Some("lmu"))
        );
        assert_eq!(root_and_game(root), (root.to_path_buf(), None));
        assert_eq!(
            root_and_game(Path::new("ACR")),
            (PathBuf::from("ACR"), None)
        );
    }

    #[test]
    fn filter_by_game() {
        let f = |game: Option<&str>| FileEntry {
            game: game.map(str::to_string),
            ..FileEntry::default()
        };
        assert!(matches_game(&f(Some("acr")), None));
        assert!(matches_game(&f(None), None));
        assert!(matches_game(&f(Some("acr")), Some("acr")));
        assert!(!matches_game(&f(Some("lmu")), Some("acr")));
        assert!(!matches_game(&f(None), Some("acr")));
    }
}
