//! Developer tools for verifying the games' shared memory interfaces
//! (Assetto Corsa Rally, Le Mans Ultimate) and inspecting recordings.
//!
//! ```text
//! tl-dev probe --seconds 60          # update rates, tearing, live values
//! tl-dev snapshot captures --label parked
//! tl-dev dump physics --file captures/parked_physics.bin
//! tl-dev diff physics captures/parked_physics.bin captures/driving_physics.bin
//! tl-dev trace --seconds 30          # exact update timeline (busy-polls one core)
//! tl-dev sim                         # fake ACR for testing the logger
//! tl-dev info recording.tlr
//! tl-dev export recording.tlr physics out.csv
//! tl-dev lmu-probe --seconds 60      # LMU: update rates, torn copies, data events
//! tl-dev lmu-sim                     # fake LMU for testing the logger
//! ```

mod codec_bench;
mod fields;
mod lmu;
mod pages;
mod probe;
mod recording;
mod sim;
mod stats;
mod trace;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use tl_acr::{Names, Page};

#[derive(Parser)]
#[command(
    version,
    about = "Shared memory diagnostics for ACR and LMU, recording tools"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Measure update rates, read tearing and copy cost; print live values every second.
    Probe {
        /// How long to measure.
        #[arg(long, default_value_t = 30)]
        seconds: u64,
        /// Polling period in microseconds.
        #[arg(long, default_value_t = 500)]
        poll_us: u64,
        /// Run even if acr.exe is not found (e.g. against a simulator).
        #[arg(long)]
        force: bool,
    },
    /// Save raw copies of all pages to `<out_dir>/<label>_<page>.bin`.
    Snapshot {
        out_dir: PathBuf,
        #[arg(long, default_value = "snap")]
        label: String,
        #[arg(long)]
        force: bool,
    },
    /// Print every field of a page, live or from a snapshot file.
    Dump {
        page: PageArg,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        force: bool,
    },
    /// Show fields that differ between two snapshots of the same page.
    Diff {
        page: PageArg,
        a: PathBuf,
        b: PathBuf,
        /// Also list fields that are all zeros in both snapshots (likely unpopulated).
        #[arg(long)]
        zeros: bool,
    },
    /// Simulate ACR shared memory (for testing the logger without the game).
    Sim {
        /// Comma-separated steps: menu:SECS, pause:SECS, restart:SECS, replay:SECS,
        /// live:STAGE:SECS[:PACE], run:STAGE:METRES[:PACE] (to the finish line; PACE
        /// scales the speed, 1.05 = 5 % faster).
        #[arg(long, default_value = sim::DEFAULT_SCRIPT)]
        script: String,
        #[arg(long, default_value_t = 333.0)]
        physics_hz: f64,
        #[arg(long, default_value_t = 60.0)]
        graphics_hz: f64,
        /// Repeat the script forever.
        #[arg(long)]
        repeat: bool,
        /// Fill `status` and `i_current_time` like ACC (real ACR leaves them at 0).
        #[arg(long)]
        acc_status: bool,
        /// Publish under the real game's names (only when the game is not running),
        /// e.g. to try `tl-dev probe` against the simulator.
        #[arg(long)]
        game_names: bool,
    },
    /// Busy-poll and record the exact time of every update to CSV (uses one core at 100 %).
    Trace {
        #[arg(long, default_value_t = 30)]
        seconds: u64,
        #[arg(long, default_value = "trace.csv")]
        out: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Compare frame encodings (compression ratio, speed) on a recording.
    CodecBench { file: PathBuf },
    /// Summarize a .tlr recording.
    Info { file: PathBuf },
    /// List the runs (restarts split runs) of a .tlr recording.
    Runs { file: PathBuf },
    /// List the corners of a run (the fastest finished run by default).
    Corners {
        file: PathBuf,
        /// 1-based run number, as in `runs`.
        #[arg(long)]
        run: Option<usize>,
    },
    /// Export all frames of one page of a .tlr recording to CSV (ACR recordings).
    Export {
        file: PathBuf,
        page: PageArg,
        out: PathBuf,
    },
    /// LMU: measure update rates, torn copies and the data events (read-only).
    LmuProbe {
        #[arg(long, default_value_t = 30)]
        seconds: u64,
        /// Polling period in microseconds.
        #[arg(long, default_value_t = 250)]
        poll_us: u64,
        /// Probe `tl-dev lmu-sim` instead of the game.
        #[arg(long)]
        sim: bool,
    },
    /// LMU: simulate the shared memory (for testing the logger without the game).
    LmuSim {
        /// Comma-separated steps: menu:SECS, pause:SECS, live:SECS.
        #[arg(long, default_value = lmu::DEFAULT_SIM_SCRIPT)]
        script: String,
        #[arg(long, default_value_t = 100.0)]
        telemetry_hz: f64,
        #[arg(long, default_value_t = 5.0)]
        scoring_hz: f64,
        /// Repeat the script forever.
        #[arg(long)]
        repeat: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum PageArg {
    Physics,
    Graphics,
    Static,
}

impl From<PageArg> for Page {
    fn from(p: PageArg) -> Self {
        match p {
            PageArg::Physics => Page::Physics,
            PageArg::Graphics => Page::Graphics,
            PageArg::Static => Page::Static,
        }
    }
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Probe {
            seconds,
            poll_us,
            force,
        } => {
            pages::check_game(force)?;
            probe::run(seconds, poll_us)
        }
        Cmd::Snapshot {
            out_dir,
            label,
            force,
        } => {
            pages::check_game(force)?;
            snapshot(&out_dir, &label)
        }
        Cmd::Dump { page, file, force } => {
            let page = Page::from(page);
            let bytes = match file {
                Some(path) => read_snapshot(page, &path)?,
                None => {
                    pages::check_game(force)?;
                    pages::LivePage::open(page)?.read().0
                }
            };
            dump(page, &bytes);
            Ok(())
        }
        Cmd::Diff { page, a, b, zeros } => {
            let page = Page::from(page);
            diff(
                page,
                &read_snapshot(page, &a)?,
                &read_snapshot(page, &b)?,
                zeros,
            );
            Ok(())
        }
        Cmd::Sim {
            script,
            physics_hz,
            graphics_hz,
            repeat,
            acc_status,
            game_names,
        } => sim::run(
            &script,
            physics_hz,
            graphics_hz,
            repeat,
            acc_status,
            if game_names {
                Names::Game
            } else {
                Names::Simulator
            },
        ),
        Cmd::Trace {
            seconds,
            out,
            force,
        } => {
            pages::check_game(force)?;
            trace::run(seconds, &out)
        }
        Cmd::CodecBench { file } => codec_bench::run(&file),
        Cmd::Info { file } => recording::info(&file),
        Cmd::Runs { file } => recording::runs(&file),
        Cmd::Corners { file, run } => recording::corners(&file, run),
        Cmd::Export { file, page, out } => {
            recording::export_csv(&file, Page::from(page).name(), &out)
        }
        Cmd::LmuProbe {
            seconds,
            poll_us,
            sim,
        } => lmu::probe(seconds, poll_us, sim),
        Cmd::LmuSim {
            script,
            telemetry_hz,
            scoring_hz,
            repeat,
        } => lmu::sim(&script, telemetry_hz, scoring_hz, repeat),
    }
}

fn snapshot(out_dir: &std::path::Path, label: &str) -> Result<()> {
    std::fs::create_dir_all(out_dir)
        .with_context(|| format!("cannot create {}", out_dir.display()))?;
    for page in Page::ALL {
        let (bytes, torn) = pages::LivePage::open(page)?.read();
        let path = out_dir.join(format!("{label}_{}.bin", page.name()));
        std::fs::write(&path, &bytes)
            .with_context(|| format!("cannot write {}", path.display()))?;
        println!(
            "{:<8} {:>5} B -> {}{}",
            page.name(),
            bytes.len(),
            path.display(),
            if torn {
                "  (WARNING: copy may be torn)"
            } else {
                ""
            }
        );
    }
    Ok(())
}

fn read_snapshot(page: Page, path: &std::path::Path) -> Result<Vec<u8>> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    if bytes.len() != page.size() {
        bail!(
            "{} has {} bytes, expected {} for the {} page",
            path.display(),
            bytes.len(),
            page.size(),
            page.name()
        );
    }
    Ok(bytes)
}

fn dump(page: Page, bytes: &[u8]) {
    for f in page.fields().iter().filter(|f| !f.is_padding()) {
        println!("{:>5}  {:<30} {}", f.offset, f.name, f.format(bytes));
    }
}

fn diff(page: Page, a: &[u8], b: &[u8], zeros: bool) {
    let mut changed = 0;
    let mut all_zero = Vec::new();
    for f in page.fields().iter().filter(|f| !f.is_padding()) {
        let (fa, fb) = (f.bytes(a), f.bytes(b));
        if fa != fb {
            changed += 1;
            println!(
                "{:>5}  {:<30} {}  ->  {}",
                f.offset,
                f.name,
                f.format(a),
                f.format(b)
            );
        } else if fa.iter().all(|&x| x == 0) {
            all_zero.push(f.name);
        }
    }
    println!("\n{changed} field(s) differ.");
    if zeros {
        println!(
            "All-zero in both ({}): {}",
            all_zero.len(),
            all_zero.join(", ")
        );
    }
}
