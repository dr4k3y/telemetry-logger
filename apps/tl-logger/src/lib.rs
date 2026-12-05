//! Shared code of the tray logger (`tl-logger`) and its console variant
//! (`tl-logger-cli`); the settings are also used by the viewer and the
//! overlay (`tl-overlay`).

#[cfg(windows)]
pub use tl_settings::notify_settings_changed;
pub use tl_settings::{
    Config, INSTANCE_MUTEX, OVERLAY_EDIT_END_EVENT, OVERLAY_EDIT_EVENT, OVERLAY_EXE,
    OVERLAY_EXIT_ALREADY_RUNNING, OVERLAY_MUTEX, OVERLAY_PREVIEW_EVENT, OVERLAY_QUIT_EVENT,
    OVERLAY_SETTINGS_EVENT, QUIT_EVENT, SETTINGS_CHANGED_EVENT, VIEWER_EXE, applog, config,
    overlay_config, sibling_exe,
};

#[cfg(windows)]
pub mod captures;
#[cfg(windows)]
pub mod overlay_process;
pub mod report;
