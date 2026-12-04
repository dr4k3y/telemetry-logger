//! Finding recordings on disk.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct FileEntry {
    pub path: PathBuf,
    pub label: String,
    /// Game id from the file header (`None` if unreadable).
    pub game: Option<String>,
    /// Game and stage from the file header (`None` if unreadable or unnamed).
    pub stage: Option<String>,
}

/// The folder to list for `dir`, and the game to show: the logger keeps each
/// game in a subfolder named after it (`ACR`, `LMU`), so picking one of those
/// lists the recordings folder above it with that game selected.
pub fn root_and_game(dir: &Path) -> (PathBuf, Option<&'static str>) {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    let game = tl_games::GAMES.iter().find(|g| {
        name.as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(g.id))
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
    tl_logger::Config::load(&tl_logger::Config::default_path())
        .unwrap_or_default()
        .output
        .dir
}

/// `.tlr` files in `dir` and its subfolders (per-game folders), newest first.
pub fn list(dir: &Path) -> Vec<FileEntry> {
    let mut found: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    collect(dir, 2, &mut found);
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .map(|(_, path, len)| {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().replace('_', " "))
                .unwrap_or_default();
            let info = tl_analysis::read_info(&path);
            FileEntry {
                label: format!("{stem}  ({:.0} MB)", len as f64 / 1e6),
                game: info.as_ref().map(|i| i.game.clone()),
                stage: info.and_then(|i| i.stage),
                path,
            }
        })
        .collect()
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<(SystemTime, PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("tlr"))
        {
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((modified, path, meta.len()));
        }
    }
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
            path: PathBuf::new(),
            label: String::new(),
            game: game.map(str::to_string),
            stage: None,
        };
        assert!(matches_game(&f(Some("acr")), None));
        assert!(matches_game(&f(None), None));
        assert!(matches_game(&f(Some("acr")), Some("acr")));
        assert!(!matches_game(&f(Some("lmu")), Some("acr")));
        assert!(!matches_game(&f(None), Some("acr")));
    }
}
