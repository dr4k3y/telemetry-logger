//! Shared code of the tray logger (`tl-logger`) and its console variant
//! (`tl-logger-cli`); the settings are also used by the viewer and the
//! overlay (`tl-overlay`).

#[cfg(windows)]
pub mod captures;
#[cfg(windows)]
pub mod overlay_process;
pub mod report;
