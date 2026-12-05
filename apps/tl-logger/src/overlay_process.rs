//! The overlay runs as its own program (`tl-overlay.exe`), so a problem in it
//! can never stop a recording. The logger starts it when an overlay is
//! switched on and stops it when they are all off or the logger exits. If it
//! exits by itself, the logger is told and starts it again
//! ([`RestartPolicy`]).

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tl_win::ProcessWatch;
use tl_win::ui::NamedEvent;

use crate::{OVERLAY_EXIT_ALREADY_RUNNING, OVERLAY_QUIT_EVENT};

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
    /// simulators). It exits by itself if this process ends. `on_exit` is
    /// called on another thread when the overlay has exited, for whatever
    /// reason.
    pub fn start(
        config: &Path,
        sim: bool,
        on_exit: impl FnOnce() + Send + 'static,
    ) -> Result<Self> {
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
        // Without the watch the overlay still runs; it is only not restarted.
        if let Ok(watch) = ProcessWatch::open(child.id()) {
            let _ = std::thread::Builder::new()
                .name("tl-overlay-watch".into())
                .spawn(move || {
                    watch.wait();
                    on_exit();
                });
        }
        Ok(Self { child })
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether the overlay is still running.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Exit code, once the overlay has exited.
    pub fn exit_code(&mut self) -> Option<i32> {
        self.child.try_wait().ok().flatten().and_then(|s| s.code())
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

/// Another overlay was running (started by the viewer for placing or
/// testing, or not yet gone after a restart of the logger): try again after
/// this long.
const RETRY_BUSY: Duration = Duration::from_secs(3);
/// Start again this long after the overlay exited by itself.
const RETRY_EXITED: Duration = Duration::from_secs(2);
/// Give up after more than [`MAX_EXITS`] exits within this time.
const EXIT_WINDOW: Duration = Duration::from_secs(60);
const MAX_EXITS: usize = 3;

/// Decides whether and when to start the overlay again after it exited, so
/// an overlay that keeps crashing is not started over and over.
#[derive(Debug, Default)]
pub struct RestartPolicy {
    exits: Vec<Instant>,
}

impl RestartPolicy {
    /// When to start the overlay again after it exited with `code`; `None`:
    /// give up (until [`RestartPolicy::reset`]).
    pub fn after_exit(&mut self, code: Option<i32>, now: Instant) -> Option<Duration> {
        if code == Some(OVERLAY_EXIT_ALREADY_RUNNING) {
            return Some(RETRY_BUSY);
        }
        self.exits
            .retain(|t| now.saturating_duration_since(*t) < EXIT_WINDOW);
        self.exits.push(now);
        (self.exits.len() <= MAX_EXITS).then_some(RETRY_EXITED)
    }

    /// Forget earlier exits (the settings changed: try again).
    pub fn reset(&mut self) {
        self.exits.clear();
    }
}

/// An exit code as Windows shows it (`0xC0000005` for an access violation).
pub fn format_exit_code(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("0x{:08X}", c as u32),
        None => "unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRASH: Option<i32> = Some(0xC000_0005_u32 as i32);

    #[test]
    fn busy_overlay_is_always_retried() {
        let mut p = RestartPolicy::default();
        let now = Instant::now();
        for _ in 0..10 {
            assert_eq!(
                p.after_exit(Some(OVERLAY_EXIT_ALREADY_RUNNING), now),
                Some(RETRY_BUSY)
            );
        }
        assert_eq!(p.after_exit(CRASH, now), Some(RETRY_EXITED));
    }

    #[test]
    fn gives_up_after_repeated_exits() {
        let mut p = RestartPolicy::default();
        let t0 = Instant::now();
        for i in 0..MAX_EXITS as u64 {
            assert_eq!(
                p.after_exit(CRASH, t0 + Duration::from_secs(i)),
                Some(RETRY_EXITED)
            );
        }
        assert_eq!(p.after_exit(CRASH, t0 + Duration::from_secs(10)), None);
        // Once the earlier exits are old enough, it is tried again.
        assert_eq!(
            p.after_exit(CRASH, t0 + EXIT_WINDOW + Duration::from_secs(20)),
            Some(RETRY_EXITED)
        );
    }

    #[test]
    fn reset_forgets_exits() {
        let mut p = RestartPolicy::default();
        let now = Instant::now();
        for _ in 0..=MAX_EXITS {
            p.after_exit(None, now);
        }
        assert_eq!(p.after_exit(None, now), None);
        p.reset();
        assert_eq!(p.after_exit(None, now), Some(RETRY_EXITED));
    }

    #[test]
    fn exit_codes_in_hex() {
        assert_eq!(format_exit_code(CRASH), "0xC0000005");
        assert_eq!(format_exit_code(Some(3)), "0x00000003");
        assert_eq!(format_exit_code(None), "unknown");
    }
}
