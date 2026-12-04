//! Names and labels of runs, files and channels.

use std::path::Path;

use tl_analysis::{Channel, Run};

use crate::loading::Open;

/// Recording and run index of the fastest finished run of all open recordings.
pub(crate) fn fastest_run(opens: &[Open]) -> Option<(usize, usize)> {
    opens
        .iter()
        .enumerate()
        .flat_map(|(fi, o)| {
            o.rec
                .runs
                .iter()
                .enumerate()
                .filter(|(_, r)| r.finished)
                .map(move |(i, r)| ((fi, i), r.stage_time))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

pub(crate) fn run_label(name: &str, run: &Run) -> String {
    match run.clock_zero {
        Some(_) => format!(
            "{name}: {}  {:.2} km",
            format_clock(run.stage_time),
            run.length / 1000.0
        ),
        None => format!("{name}: not started"),
    }
}

/// "Run 2" with one recording open, "B2" (recording B, run 2) when comparing.
pub(crate) fn run_name(noun: &str, file: usize, run: usize, multi: bool) -> String {
    if multi {
        format!("{}{}", file_letter(file), run + 1)
    } else {
        format!("{noun} {}", run + 1)
    }
}

pub(crate) fn file_letter(i: usize) -> char {
    char::from(b'A' + (i % 26) as u8)
}

pub(crate) fn format_clock(s: f32) -> String {
    let m = (s / 60.0).floor();
    format!("{}:{:06.3}", m as u32, s - m * 60.0)
}

pub(crate) fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// `name [unit]`, or just the name for unitless channels.
pub(crate) fn channel_label(ch: &Channel) -> String {
    if ch.unit.is_empty() {
        ch.name.clone()
    } else {
        format!("{} [{}]", ch.name, ch.unit)
    }
}
