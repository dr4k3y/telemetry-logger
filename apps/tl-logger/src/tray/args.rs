use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use tl_settings::{INSTANCE_MUTEX, QUIT_EVENT};
use tl_win::ui::{NamedEvent, SingleInstance};

#[derive(Parser)]
#[command(version, about = "Low-overhead sim racing telemetry logger (tray)")]
pub struct Args {
    /// Config file (default: %APPDATA%\telemetry_logger\config.toml).
    #[arg(long)]
    pub(super) config: Option<PathBuf>,
    /// Record from the `tl-dev sim` simulator instead of the game.
    #[arg(long)]
    pub(super) sim: bool,
    /// Ask a running logger to finish its recording and exit, wait until it
    /// has (used by the installer), then exit.
    #[arg(long)]
    pub(super) quit: bool,
}

/// Longest wait for a running logger to exit after `--quit`.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// `--quit`: signal the running logger and wait until it released its
/// single-instance mutex (its recording is closed by then).
pub(super) fn quit_running() -> Result<()> {
    if !NamedEvent::signal(QUIT_EVENT)? {
        return Ok(()); // not running
    }
    let deadline = std::time::Instant::now() + QUIT_WAIT;
    while std::time::Instant::now() < deadline {
        if SingleInstance::acquire(INSTANCE_MUTEX)?.is_some() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    anyhow::bail!(
        "the running logger did not exit within {} s",
        QUIT_WAIT.as_secs()
    )
}
