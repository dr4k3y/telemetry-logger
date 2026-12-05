//! The overlay runs as its own program (`tl-overlay.exe`), so a problem in it
//! can never stop a recording. The logger starts it when an overlay is
//! switched on and stops it when they are all off or the logger exits.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tl_win::ui::NamedEvent;

use crate::OVERLAY_QUIT_EVENT;

/// How long the overlay gets to exit after being asked.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// `tl-overlay.exe` next to the running program, if installed.
pub fn overlay_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("tl-overlay.exe");
    exe.is_file().then_some(exe)
}

/// A running overlay started by this process.
pub struct OverlayProcess {
    child: Child,
}

impl OverlayProcess {
    /// Start the overlay with the settings file `config` (`sim`: read the
    /// simulators). It exits by itself if this process ends.
    pub fn start(config: &Path, sim: bool) -> Result<Self> {
        let exe = overlay_exe().context("tl-overlay.exe is not installed next to the logger")?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--config")
            .arg(config)
            .arg("--parent")
            .arg(std::process::id().to_string());
        if sim {
            cmd.arg("--sim");
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("cannot start {}", exe.display()))?;
        Ok(Self { child })
    }

    /// Whether the overlay is still running.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Ask the overlay to exit; end it if it does not within [`QUIT_WAIT`].
    pub fn stop(mut self) {
        let _ = NamedEvent::signal(OVERLAY_QUIT_EVENT);
        let deadline = Instant::now() + QUIT_WAIT;
        while Instant::now() < deadline {
            if !self.running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
