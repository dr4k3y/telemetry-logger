//! Console variant of the telemetry logger: same capture as the tray app,
//! status printed to the terminal.
//!
//! ```text
//! tl-logger-cli                            # wait for the games, record automatically
//! tl-logger-cli --output-dir D:\Telemetry
//! tl-logger-cli --sim                      # record from the simulators (`tl-dev sim`)
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::Parser;
use tl_capture::status::Notify;
use tl_capture::{CaptureState, StatusSnapshot};
use tl_games::Game;
use tl_logger::captures::Captures;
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
    /// Record from the simulators (`tl-dev sim`) instead of the games.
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
    println!("config:  {}", config_path.display());
    println!(
        "output:  {}",
        args.output_dir
            .as_ref()
            .unwrap_or(&config.output.dir)
            .display()
    );

    let main_thread = thread::current();
    let notify: Notify = Arc::new(move || main_thread.unpark());
    let output_dir = args.output_dir.clone();
    let captures = Captures::start(&config, args.sim, Some(notify), |cfg| {
        if let Some(dir) = &output_dir {
            cfg.output.dir = dir.clone();
        }
    })?;
    let names: Vec<&str> = captures.games().map(|g| g.name).collect();
    if names.is_empty() {
        anyhow::bail!("no game enabled in {}", config_path.display());
    }
    for g in captures.games() {
        match config.polling(g) {
            Some(p) => println!(
                "{}: polling {} us, {} us after a new physics step",
                g.name,
                p.period.as_micros(),
                p.after_step.as_micros()
            ),
            None => println!("{}: waits for the game's data events", g.name),
        }
    }
    println!("Waiting for {}... (Ctrl+C to stop)\n", names.join(", "));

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
    let mut last = captures.statuses();
    let mut last_progress = Instant::now();
    while !stop.load(Ordering::Relaxed) && deadline.is_none_or(|d| started.elapsed() < d) {
        thread::park_timeout(Duration::from_secs(1));
        let all = captures.statuses();
        print_changes(&last, &all);
        if last_progress.elapsed() >= Duration::from_secs(10) {
            last_progress = Instant::now();
            for (g, s) in all
                .iter()
                .filter(|(_, s)| s.state == CaptureState::Recording)
            {
                println!(
                    "  {} recording: {} frames, {:.2} MB, {} dropped",
                    g.id,
                    s.frames_written,
                    s.bytes_written as f64 / 1e6,
                    s.dropped_frames
                );
            }
        }
        last = all;
    }

    println!("\nstopping...");
    let all = captures.shutdown();
    print_changes(&last, &all);
    Ok(())
}

/// Print what changed in each game's status; with several games watched,
/// lines are prefixed with the game id.
fn print_changes(old: &[(&Game, StatusSnapshot)], new: &[(&Game, StatusSnapshot)]) {
    let several = new.len() > 1;
    for (game, s) in new {
        let before = old
            .iter()
            .find(|(g, _)| g.id == game.id)
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        for line in report::changes(&before, s) {
            if several {
                println!("{}: {line}", game.id);
            } else {
                println!("{line}");
            }
        }
    }
}
