//! Telemetry logger. Runs in the background and records automatically while
//! you drive.
//!
//! ```text
//! tl-logger --console                      # print status to the terminal
//! tl-logger --console --output-dir D:\Telemetry
//! tl-logger --console --sim                # record from `tl-dev sim`
//! ```

mod config;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use tl_acr::AcrSource;
use tl_capture::status::Notify;
use tl_capture::{Capture, CaptureState, StatusSnapshot};

use crate::config::Config;

#[derive(Parser)]
#[command(version, about = "Low-overhead sim racing telemetry logger")]
struct Args {
    /// Run in the terminal and print status instead of using the tray icon.
    #[arg(long)]
    console: bool,
    /// Folder for recordings (overrides the config file).
    #[arg(long)]
    output_dir: Option<PathBuf>,
    /// Config file (default: %APPDATA%\telemetry_logger\config.toml).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Record from the `tl-dev sim` simulator instead of the game.
    #[arg(long)]
    sim: bool,
    /// Stop cleanly after this many seconds (for tests and measurements).
    #[arg(long)]
    exit_after: Option<u64>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if !args.console {
        bail!("tray mode is not implemented yet; run with --console");
    }
    run_console(args)
}

fn run_console(args: Args) -> Result<()> {
    let config_path = args.config.unwrap_or_else(Config::default_path);
    let config = Config::load(&config_path)?;
    let mut capture_cfg = config.capture_config();
    if let Some(dir) = args.output_dir {
        capture_cfg.output.dir = dir;
    }
    println!("config:  {}", config_path.display());
    println!("output:  {}", capture_cfg.output.dir.display());
    println!(
        "polling: {} us, {} us after a new physics step",
        capture_cfg.poll_period.as_micros(),
        capture_cfg.poll_after_frame.as_micros()
    );
    println!("Waiting for Assetto Corsa Rally... (Ctrl+C to stop)\n");

    let source = if args.sim {
        AcrSource::simulated()
    } else {
        AcrSource::new()
    };
    let main_thread = thread::current();
    let notify: Notify = Arc::new(move || main_thread.unpark());
    let capture = Capture::start(source, capture_cfg, Some(notify))?;
    capture.set_auto_record(config.capture.auto_record);

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let main_thread = thread::current();
        ctrlc::set_handler(move || {
            stop.store(true, Ordering::Relaxed);
            main_thread.unpark();
        })?;
    }

    let started = Instant::now();
    let deadline = args.exit_after.map(Duration::from_secs);
    let mut last = StatusSnapshot::default();
    let mut last_progress = Instant::now();
    while !stop.load(Ordering::Relaxed) && deadline.is_none_or(|d| started.elapsed() < d) {
        thread::park_timeout(Duration::from_secs(1));
        let s = capture.status();
        print_changes(&last, &s);
        if s.state == CaptureState::Recording && last_progress.elapsed() >= Duration::from_secs(10)
        {
            last_progress = Instant::now();
            println!(
                "  recording: {} frames, {:.2} MB, {} dropped",
                s.frames_written,
                s.bytes_written as f64 / 1e6,
                s.dropped_frames
            );
        }
        last = s;
    }

    println!("\nstopping...");
    let s = capture.shutdown();
    print_changes(&last, &s);
    Ok(())
}

fn print_changes(old: &StatusSnapshot, new: &StatusSnapshot) {
    if new.state != old.state {
        println!("[{:?}]", new.state);
    }
    if new.current_file != old.current_file
        && let Some(f) = &new.current_file
    {
        println!("  writing {}", f.display());
    }
    if new.last_file != old.last_file
        && let Some(f) = &new.last_file
    {
        println!(
            "  saved   {} ({} frames, {:.2} MB, {} dropped)",
            f.display(),
            new.frames_written,
            new.bytes_written as f64 / 1e6,
            new.dropped_frames
        );
    }
    if new.warning != old.warning
        && let Some(w) = &new.warning
    {
        println!("  WARNING: {w}");
    }
    if new.error != old.error
        && let Some(e) = &new.error
    {
        println!("  ERROR: {e}");
    }
}
