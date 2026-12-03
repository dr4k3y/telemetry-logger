//! Finding recordings on disk.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct FileEntry {
    pub path: PathBuf,
    pub label: String,
    /// Game and stage from the file header (`None` if unreadable).
    pub stage: Option<String>,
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
            FileEntry {
                label: format!("{stem}  ({:.0} MB)", len as f64 / 1e6),
                stage: tl_analysis::read_stage(&path),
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
