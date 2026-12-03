//! Console variant of the telemetry logger: same capture as the tray app,
//! status printed to the terminal.
//!
//! ```text
//! tl-logger-cli                            # wait for the game, record automatically
//! tl-logger-cli --output-dir D:\Telemetry
//! tl-logger-cli --sim                      # record from `tl-dev sim`
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::Parser;
use tl_acr::AcrSource;
use tl_capture::status::Notify;
use tl_capture::{Capture, CaptureState, StatusSnapshot};

use tl_logger::{Config, report};

#[derive(Parser)]
#[command(version, about = "Low-overhead sim racing telemetry logger (console)")]
struct Args {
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
    for line in report::changes(old, new) {
        println!("{line}");
    }
}
