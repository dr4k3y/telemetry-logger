//! Telemetry logger tray app. Sits in the notification area, waits for the
//! game and records automatically while you drive.
//!
//! ```text
//! tl-logger                      # tray icon (use tl-logger-cli for a terminal)
//! tl-logger --sim                # record from `tl-dev sim`
//! tl-logger --config my.toml
//! ```
//!
//! The UI thread blocks in `GetMessageW` and is woken only by the tray icon,
//! by capture state changes and, while recording, by a 2 s timer that
//! refreshes the tooltip.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
fn main() {
    use clap::Parser;
    use tl_settings::applog::{AppLog, log_panics};
    use tl_win::ui::{MessageKind, message_box};

    log_panics(AppLog::default_path());
    // No console: show argument and startup errors in a message box.
    let args = match tray::Args::try_parse() {
        Ok(a) => a,
        Err(e) => {
            let kind = if e.use_stderr() {
                MessageKind::Error
            } else {
                MessageKind::Info
            };
            message_box("Telemetry logger", &e.to_string(), kind);
            return;
        }
    };
    if let Err(e) = tray::run(args) {
        message_box("Telemetry logger", &format!("{e:#}"), MessageKind::Error);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tl-logger only runs on Windows");
}
