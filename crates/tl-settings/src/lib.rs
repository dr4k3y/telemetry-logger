//! Settings and IPC names shared by the logger, the viewer and the overlay.

pub mod applog;
pub mod config;
pub mod overlay_config;

use std::path::PathBuf;

pub use config::Config;

/// File name of the viewer program, next to the logger.
pub const VIEWER_EXE: &str = "tl-viewer.exe";

/// File name of the overlay program, next to the logger.
pub const OVERLAY_EXE: &str = "tl-overlay.exe";

/// `%LOCALAPPDATA%\telemetry_logger`: the folder for logs and caches.
pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("telemetry_logger")
}

/// `name` next to the running program, if that file exists.
pub fn sibling_exe(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name(name);
    exe.is_file().then_some(exe)
}

/// `tl-overlay.exe` next to the running program, if installed.
pub fn overlay_exe() -> Option<PathBuf> {
    sibling_exe(OVERLAY_EXE)
}

/// Event the tray logger waits on; signalled by the viewer after it saved
/// new settings, so the logger reloads them right away.
pub const SETTINGS_CHANGED_EVENT: &str = "Local\\telemetry_logger_settings_changed";

/// Event the tray logger waits on to exit cleanly (finishing the current
/// recording); signalled by `tl-logger --quit`, which the installer runs
/// before replacing or removing the program.
pub const QUIT_EVENT: &str = "Local\\telemetry_logger_quit";

/// Named mutex held by the running tray logger.
pub const INSTANCE_MUTEX: &str = "Local\\telemetry_logger_tray";

/// Event the overlay (`tl-overlay`) waits on to reload the settings. Separate
/// from [`SETTINGS_CHANGED_EVENT`]: an auto-reset event wakes only one program.
pub const OVERLAY_SETTINGS_EVENT: &str = "Local\\telemetry_logger_overlay_settings";

/// Event that asks the overlay to exit (signalled by the logger).
pub const OVERLAY_QUIT_EVENT: &str = "Local\\telemetry_logger_overlay_quit";

/// Event that asks the overlay to show sample values for a few seconds.
pub const OVERLAY_PREVIEW_EVENT: &str = "Local\\telemetry_logger_overlay_preview";

/// Event that starts the overlay's edit mode (drag it into place).
pub const OVERLAY_EDIT_EVENT: &str = "Local\\telemetry_logger_overlay_edit";

/// Event that ends the overlay's edit mode.
pub const OVERLAY_EDIT_END_EVENT: &str = "Local\\telemetry_logger_overlay_edit_end";

/// Named mutex held by the running overlay.
pub const OVERLAY_MUTEX: &str = "Local\\telemetry_logger_overlay";

/// Exit code of `tl-overlay` when another overlay was already running (it
/// passed its request on to that one). The logger tries again a little later.
pub const OVERLAY_EXIT_ALREADY_RUNNING: i32 = 3;

/// Tell a running logger (and overlay) that the settings file changed.
/// Returns `false` if no logger is running (it reads the settings when it
/// starts).
#[cfg(windows)]
pub fn notify_settings_changed() -> std::io::Result<bool> {
    // The overlay reloads its own settings; it may run without the logger.
    let _ = tl_win::ui::NamedEvent::signal(OVERLAY_SETTINGS_EVENT);
    tl_win::ui::NamedEvent::signal(SETTINGS_CHANGED_EVENT)
}
