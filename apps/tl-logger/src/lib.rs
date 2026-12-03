//! Shared code of the tray logger (`tl-logger`) and its console variant
//! (`tl-logger-cli`).

pub mod applog;
#[cfg(windows)]
pub mod captures;
pub mod config;
pub mod report;

pub use config::Config;

/// Event the tray logger waits on; signalled by the viewer after it saved
/// new settings, so the logger reloads them right away.
pub const SETTINGS_CHANGED_EVENT: &str = "Local\\telemetry_logger_settings_changed";

/// Event the tray logger waits on to exit cleanly (finishing the current
/// recording); signalled by `tl-logger --quit`, which the installer runs
/// before replacing or removing the program.
pub const QUIT_EVENT: &str = "Local\\telemetry_logger_quit";

/// Named mutex held by the running tray logger.
pub const INSTANCE_MUTEX: &str = "Local\\telemetry_logger_tray";

/// Tell a running logger that the settings file changed. Returns `false`
/// if no logger is running (it reads the settings when it starts).
#[cfg(windows)]
pub fn notify_settings_changed() -> std::io::Result<bool> {
    tl_win::ui::NamedEvent::signal(SETTINGS_CHANGED_EVENT)
}
