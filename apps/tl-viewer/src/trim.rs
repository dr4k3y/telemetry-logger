//! Trimming all recordings of a folder on a background thread (Settings >
//! Recordings > Trim recordings). The window polls the shared progress.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui;
use tl_analysis::TrimOutcome;

/// Progress and results of a trim job.
#[derive(Default)]
pub(crate) struct Progress {
    /// Recordings listed by the job (0 until the folder is read).
    pub(crate) total: usize,
    /// Recordings handled so far.
    pub(crate) done: usize,
    pub(crate) trimmed: usize,
    pub(crate) deleted: usize,
    pub(crate) unchanged: usize,
    pub(crate) failed: usize,
    /// Path and error of the first recording that failed.
    pub(crate) first_error: Option<String>,
    /// Recordings that were trimmed or deleted.
    pub(crate) changed: Vec<PathBuf>,
    pub(crate) finished: bool,
}

impl Progress {
    fn record(&mut self, path: PathBuf, result: anyhow::Result<TrimOutcome>) {
        self.done += 1;
        match result {
            Ok(TrimOutcome::Unchanged) => self.unchanged += 1,
            Ok(TrimOutcome::Trimmed { .. }) => {
                self.trimmed += 1;
                self.changed.push(path);
            }
            Ok(TrimOutcome::Deleted) => {
                self.deleted += 1;
                self.changed.push(path);
            }
            Err(e) => {
                self.failed += 1;
                if self.first_error.is_none() {
                    self.first_error = Some(format!("{}: {e:#}", path.display()));
                }
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Trimmer {
    state: Arc<Mutex<Progress>>,
}

impl Trimmer {
    /// Trim every recording in the game subfolders of `dir` in the background.
    /// Recordings directly in `dir` are trimmed only with `include_root`
    /// (the logger saves there when `per_game_subfolders` is off).
    pub(crate) fn start(
        ctx: &egui::Context,
        dir: &Path,
        include_root: bool,
        zstd_level: i32,
    ) -> Self {
        let t = Self {
            state: Arc::new(Mutex::new(Progress::default())),
        };
        let (u, ctx, dir) = (t.clone(), ctx.clone(), dir.to_path_buf());
        std::thread::spawn(move || {
            let files = tl_games::find_recordings(&dir, include_root);
            u.update(&ctx, |p| p.total = files.len());
            for (path, _) in files {
                let result = tl_games::trim_recording(&path, zstd_level);
                u.update(&ctx, |p| p.record(path, result));
            }
            u.update(&ctx, |p| p.finished = true);
        });
        t
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Progress> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, ctx: &egui::Context, f: impl FnOnce(&mut Progress)) {
        f(&mut self.lock());
        ctx.request_repaint();
    }
}

/// One line describing the results of a trim job.
pub(crate) fn trim_summary(
    trimmed: usize,
    deleted: usize,
    unchanged: usize,
    failed: usize,
) -> String {
    if trimmed + deleted + unchanged + failed == 0 {
        return "No recordings found.".into();
    }
    let failed = if failed > 0 {
        format!(", {failed} failed")
    } else {
        String::new()
    };
    format!("Trimmed {trimmed} recordings, deleted {deleted}, {unchanged} unchanged{failed}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_lists_the_counts() {
        assert_eq!(trim_summary(0, 0, 0, 0), "No recordings found.");
        assert_eq!(
            trim_summary(3, 2, 5, 0),
            "Trimmed 3 recordings, deleted 2, 5 unchanged."
        );
        assert_eq!(
            trim_summary(0, 0, 2, 1),
            "Trimmed 0 recordings, deleted 0, 2 unchanged, 1 failed."
        );
    }

    #[test]
    fn progress_counts_each_outcome() {
        let mut p = Progress::default();
        p.record(PathBuf::from("a.tlr"), Ok(TrimOutcome::Unchanged));
        p.record(
            PathBuf::from("b.tlr"),
            Ok(TrimOutcome::Trimmed {
                kept: 1,
                removed: 1,
            }),
        );
        p.record(PathBuf::from("c.tlr"), Ok(TrimOutcome::Deleted));
        p.record(PathBuf::from("d.tlr"), Err(anyhow::anyhow!("locked")));
        p.record(PathBuf::from("e.tlr"), Err(anyhow::anyhow!("denied")));
        assert_eq!(p.done, 5);
        assert_eq!((p.unchanged, p.trimmed, p.deleted, p.failed), (1, 1, 1, 2));
        assert_eq!(p.changed, [PathBuf::from("b.tlr"), PathBuf::from("c.tlr")]);
        assert!(
            p.first_error
                .as_deref()
                .is_some_and(|e| e.starts_with("d.tlr"))
        );
    }
}
