use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::source::Phase;

/// High-level state, e.g. for the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureState {
    /// Game not running.
    #[default]
    Waiting,
    /// Game running, not recording.
    Attached,
    Recording,
    Stopped,
}

/// Snapshot of the pipeline state shown to the user.
#[derive(Debug, Clone, Default)]
pub struct StatusSnapshot {
    pub state: CaptureState,
    pub game: Option<&'static str>,
    pub auto_record: bool,
    /// File being written (`.tlr.part`).
    pub current_file: Option<PathBuf>,
    /// Last completed recording.
    pub last_file: Option<PathBuf>,
    /// Folder used for the current or last recording.
    pub output_dir: Option<PathBuf>,
    /// Non-fatal problems: fallback folder in use, low disk space, dropped frames.
    pub warning: Option<String>,
    /// Last error (e.g. a failed write).
    pub error: Option<String>,
    pub bytes_written: u64,
    pub frames_written: u64,
    pub dropped_frames: u64,
    /// Game phase while recording (`None` when not recording). Nothing is
    /// written while it is not [`Phase::Live`].
    pub phase: Option<Phase>,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Status shared between the pipeline threads and the UI. Updated only on
/// state changes and about once per second, never in the sampling hot path.
#[derive(Clone)]
pub(crate) struct SharedStatus {
    inner: Arc<Mutex<StatusSnapshot>>,
    notify: Option<Notify>,
}

impl SharedStatus {
    pub fn new(notify: Option<Notify>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(StatusSnapshot {
                auto_record: true,
                ..StatusSnapshot::default()
            })),
            notify,
        }
    }

    pub fn get(&self) -> StatusSnapshot {
        self.lock().clone()
    }

    /// Modify the status and notify the UI.
    pub fn update(&self, f: impl FnOnce(&mut StatusSnapshot)) {
        f(&mut self.lock());
        if let Some(n) = &self.notify {
            n();
        }
    }

    /// Modify the status without notifying (frequent counters).
    pub fn update_quiet(&self, f: impl FnOnce(&mut StatusSnapshot)) {
        f(&mut self.lock());
    }

    fn lock(&self) -> MutexGuard<'_, StatusSnapshot> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}
