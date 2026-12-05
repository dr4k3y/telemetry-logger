//! `tl-dev info` / `tl-dev export`: inspect `.tlr` recordings.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use tl_acr::{FieldKind, Page};
use tl_analysis::fastest_finished;
use tl_format::{ChunkKind, Reader};

fn page_by_name(name: &str) -> Option<Page> {
    Page::ALL.into_iter().find(|p| p.name() == name)
}

fn event_name(kind: u16) -> &'static str {
    match kind {
        tl_capture::events::RECORDING_START => "recording start",
        tl_capture::events::PHASE => "phase",
        tl_capture::events::RECORDING_STOP => "recording stop",
        _ => "unknown",
    }
}

#[derive(Default)]
struct PageSummary {
    chunks: u64,
    frames: u64,
    raw: u64,
    stored: u64,
    /// Gaps in the packet counter (frames the logger did not see).
    missed: u64,
    /// Timestamp and packet id of the previous frame.
    last: Option<(i64, i32)>,
}

pub fn info(path: &Path) -> Result<()> {
    let size = std::fs::metadata(path)?.len();
    let mut r =
        Reader::open_path(path).with_context(|| format!("cannot open {}", path.display()))?;
    let h = r.header().clone();
    println!("{}  ({:.2} MB)", path.display(), size as f64 / 1e6);
    for (k, v) in &h.meta {
        println!("  {k:<12} {v}");
    }

    let scan = r.scan()?;
    let mut pages: BTreeMap<u16, PageSummary> = BTreeMap::new();
    let mut last_ts = h.start_qpc;
    let mut events = Vec::new();
    let mut end_stats = None;

    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames => {
                let s = pages.entry(c.header.page).or_default();
                s.chunks += 1;
                s.frames += u64::from(c.header.count);
                s.raw += u64::from(c.header.raw_len);
                s.stored += u64::from(c.header.stored_len);
                last_ts = last_ts.max(c.header.last_ts);
                let has_counter = h
                    .page(c.header.page)
                    .and_then(|p| page_by_name(&p.name))
                    // Graphics is deliberately decimated, so only physics gaps are
                    // losses (unless physics was recorded at a reduced rate too).
                    .is_some_and(|p| {
                        p == Page::Physics
                            && h.meta(&tl_format::meta::record_rate("physics")).is_none()
                    });
                if has_counter {
                    let frames = r.read_frames(c)?;
                    // Only gaps inside continuous sampling count as missed;
                    // pauses and restarts also advance or reset the counter.
                    let continuous = h.qpc_frequency as i64 / 50; // 20 ms
                    for (ts, f) in frames.iter() {
                        let id = i32::from_le_bytes([f[0], f[1], f[2], f[3]]);
                        if let Some((prev_ts, prev)) = s.last
                            && ts - prev_ts < continuous
                        {
                            s.missed +=
                                (i64::from(id.wrapping_sub(prev)) - 1).clamp(0, 1000) as u64;
                        }
                        s.last = Some((ts, id));
                    }
                }
            }
            ChunkKind::Events => events.extend(r.read_events(c)?),
            ChunkKind::End => end_stats = Some(r.read_end_stats(c)?),
        }
    }

    let duration = h.seconds(last_ts);
    println!("\n  duration     {duration:.1} s");
    println!(
        "  {:<10} {:>8} {:>9} {:>8} {:>10} {:>10} {:>7}",
        "page", "chunks", "frames", "rate/s", "raw MB", "stored MB", "missed"
    );
    for (id, s) in &pages {
        let name = h.page(*id).map_or("?", |p| p.name.as_str());
        println!(
            "  {:<10} {:>8} {:>9} {:>8.1} {:>10.2} {:>10.3} {:>7}",
            name,
            s.chunks,
            s.frames,
            s.frames as f64 / duration.max(1e-9),
            s.raw as f64 / 1e6,
            s.stored as f64 / 1e6,
            s.missed
        );
    }
    let (raw, stored): (u64, u64) = pages
        .values()
        .fold((0, 0), |a, s| (a.0 + s.raw, a.1 + s.stored));
    if stored > 0 {
        println!("  compression  {:.1}x", raw as f64 / stored as f64);
    }

    println!("\n  events:");
    for e in &events {
        let detail = match e.kind {
            tl_capture::events::PHASE => match e.data.first() {
                Some(0) => "menu".to_string(),
                Some(1) => "live".to_string(),
                Some(2) => "paused".to_string(),
                Some(3) => "replay".to_string(),
                other => format!("{other:?}"),
            },
            _ => String::from_utf8_lossy(&e.data).into_owned(),
        };
        println!(
            "    {:>8.3} s  {} {}",
            h.seconds(e.ts),
            event_name(e.kind),
            detail
        );
    }
    match (end_stats, scan.damaged_tail) {
        (Some(stats), _) => {
            println!("\n  closed cleanly:");
            for (k, v) in stats {
                println!("    {k:<16} {v}");
            }
        }
        (None, Some(why)) => println!("\n  NOT closed cleanly, damaged tail: {why}"),
        (None, None) => println!("\n  NOT closed cleanly (no End chunk; still being written?)"),
    }
    Ok(())
}

/// Export every frame of one page to CSV (time + all fields, arrays expanded).
pub fn export_csv(path: &Path, page_name: &str, out: &Path) -> Result<()> {
    let page = page_by_name(page_name).with_context(|| format!("unknown page {page_name}"))?;
    let mut r = Reader::open_path(path)?;
    let h = r.header().clone();
    let Some(info) = h.pages.iter().find(|p| p.name == page_name) else {
        bail!("{} has no {page_name} page", path.display());
    };
    if info.size as usize != page.size() {
        bail!(
            "page size {} does not match the ACR layout ({})",
            info.size,
            page.size()
        );
    }
    let fields: Vec<_> = page.fields().iter().filter(|f| !f.is_padding()).collect();

    let mut w = BufWriter::new(File::create(out)?);
    let mut cols = vec!["t_s".to_string()];
    for f in &fields {
        if f.kind == FieldKind::WChar || f.count == 1 {
            cols.push(f.name.to_string());
        } else {
            cols.extend((0..f.count).map(|i| format!("{}[{i}]", f.name)));
        }
    }
    writeln!(w, "{}", cols.join(","))?;

    let mut rows = 0u64;
    for c in r.scan()?.chunks {
        if c.header.kind != ChunkKind::Frames || c.header.page != info.id {
            continue;
        }
        let frames = r.read_frames(&c)?;
        for (ts, f) in frames.iter() {
            let mut line = format!("{:.6}", h.seconds(ts));
            for field in &fields {
                let b = field.bytes(f);
                match field.kind {
                    FieldKind::WChar => {
                        line.push(',');
                        line.push_str(&field.format(f).replace(',', ";"));
                    }
                    FieldKind::F32 => {
                        for v in b.as_chunks::<4>().0 {
                            line.push_str(&format!(
                                ",{}",
                                f32::from_le_bytes([v[0], v[1], v[2], v[3]])
                            ));
                        }
                    }
                    FieldKind::I32 => {
                        for v in b.as_chunks::<4>().0 {
                            line.push_str(&format!(
                                ",{}",
                                i32::from_le_bytes([v[0], v[1], v[2], v[3]])
                            ));
                        }
                    }
                }
            }
            writeln!(w, "{line}")?;
            rows += 1;
        }
    }
    w.flush()?;
    println!("wrote {rows} rows to {}", out.display());
    Ok(())
}

/// Print the runs found by the viewer's analysis.
pub fn runs(path: &Path) -> Result<()> {
    let t = std::time::Instant::now();
    let (rec, _) = tl_games::open_recording(path, &[])?;
    println!(
        "{} / {}: {:.1} s, {} physics frames (opened in {:.0} ms)",
        rec.car(),
        rec.track(),
        rec.duration(),
        rec.frame_t.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    for r in &rec.runs {
        let clock = r.clock_zero.map_or("never started".to_string(), |z| {
            format!("clock 0 at {z:.2} s")
        });
        println!(
            "  run {}: from {:>7.2} s, {clock}, stage time {:.3} s, {:.0} m, {} physics frames, {}",
            r.index + 1,
            r.start,
            r.stage_time,
            r.length,
            r.frames.len(),
            if r.finished {
                "finished"
            } else {
                "not finished"
            }
        );
    }
    Ok(())
}

/// Print the corners of one run: the fastest finished run, else the first,
/// unless `run` gives a 1-based run number.
pub fn corners(path: &Path, run: Option<usize>) -> Result<()> {
    let (rec, _) = tl_games::open_recording(path, &[])?;
    let run = match run {
        Some(0) => bail!("--run is 1-based"),
        Some(n) => rec
            .runs
            .get(n - 1)
            .with_context(|| format!("no run {n}, the recording has {}", rec.runs.len()))?,
        None => fastest_finished(rec.runs.iter(), |r| r)
            .or(rec.runs.first())
            .context("the recording has no runs")?,
    };
    let list = tl_analysis::run_corners(&rec, run);
    println!(
        "{} / {}: run {}, {:.0} m",
        rec.car(),
        rec.track(),
        run.index + 1,
        run.length
    );
    println!(
        "  {:>3} {:<2} {:>5} {:>7} {:>7} {:>7} {:>7} {:>7} {:>8}",
        "#", "T", "angle", "entry", "apex", "exit", "start", "end", "time"
    );
    for c in &list {
        let time = tl_analysis::segment_time(&run.x_dist, &run.x_time, c.start, c.end)
            .map_or("-".to_string(), |t| format!("{t:.2} s"));
        let turn = match c.turn {
            tl_analysis::Turn::Left => "L",
            tl_analysis::Turn::Right => "R",
        };
        println!(
            "  {:>3} {:<2} {:>4.0}° {:>7.0} {:>7.0} {:>7.0} {:>7.0} {:>7.0} {:>8}",
            c.number, turn, c.angle_deg, c.entry, c.apex, c.exit, c.start, c.end, time
        );
    }
    println!("{} corners, run length {:.0} m", list.len(), run.length);
    Ok(())
}
