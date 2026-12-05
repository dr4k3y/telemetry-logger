//! Shared code of the tray logger (`tl-logger`) and its console variant
//! (`tl-logger-cli`). The settings live in `tl-settings`.

#[cfg(windows)]
pub mod captures;
#[cfg(windows)]
pub mod overlay_process;
pub mod report;
