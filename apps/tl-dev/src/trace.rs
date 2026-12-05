//! `tl-dev trace`: record the exact moment of every physics/graphics update by
//! busy-polling (one CPU core at 100 % for the duration). The CSV is used to
//! design and evaluate the logger's polling strategy offline.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use tl_acr::{Page, Physics};
use tl_win::{qpc_frequency, qpc_now};

use crate::pages::LivePage;
use crate::stats::percentile;

pub fn run(seconds: u64, out: &Path) -> Result<()> {
    // Create the output first: a bad path must fail now, not after the measurement.
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    let file = File::create(out).with_context(|| format!("cannot create {}", out.display()))?;
    let mut w = BufWriter::new(file);

    let phys = LivePage::open(Page::Physics)?;
    let gfx = LivePage::open(Page::Graphics)?;
    let air_temp = core::mem::offset_of!(Physics, air_temp);

    let freq = qpc_frequency();
    let start = qpc_now();
    let end = start + seconds as i64 * freq;
    let to_us = |t: i64| (t - start) as f64 * 1e6 / freq as f64;

    // Preallocate so the spin loop does not allocate: (qpc, page, id, zeroed).
    let mut events: Vec<(i64, u8, i32, bool)> = Vec::with_capacity(seconds as usize * 2_000);
    let mut last_phys = phys.map.read_i32(0);
    let mut last_gfx = gfx.map.read_i32(0);
    println!("busy-polling for {seconds} s (one core at 100 %)...");

    loop {
        let now = qpc_now();
        if now >= end {
            break;
        }
        let p = phys.map.read_i32(0);
        if p != last_phys {
            let zeroed = phys.map.read_i32(air_temp) == 0;
            events.push((now, 0, p, zeroed));
            last_phys = p;
        }
        let g = gfx.map.read_i32(0);
        if g != last_gfx {
            events.push((now, 1, g, false));
            last_gfx = g;
        }
        std::hint::spin_loop();
    }

    writeln!(w, "t_us,page,packet_id,zeroed")?;
    for &(t, page, id, zeroed) in &events {
        writeln!(w, "{:.1},{},{},{}", to_us(t), page, id, u8::from(zeroed))?;
    }
    w.flush()?;

    // Quick summary of live physics intervals.
    let mut iv: Vec<f64> = Vec::new();
    let phys_live: Vec<(i64, i32)> = events
        .iter()
        .filter(|e| e.1 == 0 && !e.3)
        .map(|e| (e.0, e.2))
        .collect();
    for pair in phys_live.windows(2) {
        if pair[1].1.wrapping_sub(pair[0].1) == 1 {
            iv.push((pair[1].0 - pair[0].0) as f64 * 1e6 / freq as f64);
        }
    }
    iv.sort_by(f64::total_cmp);
    println!("{} events written to {}", events.len(), out.display());
    if !iv.is_empty() {
        let n = iv.len();
        let below = |us: f64| iv.iter().filter(|&&x| x < us).count() as f64 * 100.0 / n as f64;
        println!(
            "live physics intervals (us): min {:.0}  median {:.0}  p99 {:.0}  max {:.0}",
            percentile(&iv, 0.0),
            percentile(&iv, 0.5),
            percentile(&iv, 0.99),
            percentile(&iv, 1.0)
        );
        println!(
            "share of intervals below 0.5 ms: {:.1} %, below 1 ms: {:.1} %, below 1.5 ms: {:.1} %",
            below(500.0),
            below(1000.0),
            below(1500.0)
        );
    }
    Ok(())
}
