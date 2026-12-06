//! In-game overlay: shows the time delta of the current run against the
//! fastest known run (the best of the session, or of a saved recording if
//! that is faster) and the user's custom widgets, each in its own window.
//! Started by the logger while an overlay is switched on; the viewer starts
//! it for placing (`--edit`) and testing (`--preview`).
//!
//! ```text
//! tl-overlay                       # follow the games (settings from config.toml)
//! tl-overlay --sim                 # follow the simulators (`tl-dev sim`, `tl-dev lmu-sim`)
//! tl-overlay --edit                # drag the overlay into place, Enter when done
//! tl-overlay --preview             # show sample values for 10 s
//! ```
//!
//! The overlay reads the games' shared memory read-only, like the logger,
//! and draws a click-through window on top: it shows over games in windowed
//! or borderless mode, not in exclusive fullscreen.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod reference;
#[cfg(windows)]
mod slots;
#[cfg(windows)]
mod widgets;

#[cfg(windows)]
fn main() {
    use std::path::PathBuf;

    use clap::Parser;
    use tl_settings::applog::{AppLog, log_panics};
    use tl_win::ui::{MessageKind, NamedEvent, SingleInstance, message_box};

    log_panics(AppLog::path_for("overlay"));

    #[derive(Parser)]
    #[command(version, about = "In-game time delta overlay")]
    struct Args {
        /// Config file (default: %APPDATA%\telemetry_logger\config.toml).
        #[arg(long)]
        config: Option<PathBuf>,
        /// Follow the simulators (`tl-dev sim`, `tl-dev lmu-sim`) instead of the games.
        #[arg(long)]
        sim: bool,
        /// Exit when the process with this id (the logger) ends.
        #[arg(long)]
        parent: Option<u32>,
        /// Show sample values for a few seconds.
        #[arg(long)]
        preview: bool,
        /// Drag the overlay into place (Ctrl + mouse wheel: size, Enter: done).
        #[arg(long)]
        edit: bool,
    }

    let args = match Args::try_parse() {
        Ok(a) => a,
        Err(e) => {
            message_box("Telemetry overlay", &e.to_string(), MessageKind::Info);
            return;
        }
    };
    let instance = match SingleInstance::acquire(tl_settings::OVERLAY_MUTEX) {
        Ok(i) => i,
        Err(e) => {
            message_box("Telemetry overlay", &format!("{e}"), MessageKind::Error);
            return;
        }
    };
    let Some(_instance) = instance else {
        // Already running: pass the request on to it.
        if args.edit {
            let _ = NamedEvent::signal(tl_settings::OVERLAY_EDIT_EVENT);
        } else if args.preview {
            let _ = NamedEvent::signal(tl_settings::OVERLAY_PREVIEW_EVENT);
        }
        // Tells the logger (if it started us) to try again later.
        std::process::exit(tl_settings::OVERLAY_EXIT_ALREADY_RUNNING);
    };
    let opts = app::Options {
        config: args
            .config
            .unwrap_or_else(tl_settings::Config::default_path),
        sim: args.sim,
        parent: args.parent,
        preview: args.preview,
        edit: args.edit,
    };
    if let Err(e) = app::run(opts) {
        message_box("Telemetry overlay", &format!("{e:#}"), MessageKind::Error);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tl-overlay only runs on Windows");
}
