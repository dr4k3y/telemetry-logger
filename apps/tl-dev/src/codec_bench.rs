//! `tl-dev codec-bench`: compare frame encodings on a real recording
//! (compression ratio and CPU cost), to choose the `.tlr` chunk encoding.

use std::path::Path;
use std::time::Instant;

use anyhow::{Result, bail};
use tl_format::{ChunkKind, Reader};

/// Frames of one page, grouped like the writer groups them (one chunk each).
fn load_chunks(path: &Path, page_name: &str) -> Result<(usize, Vec<Vec<u8>>)> {
    let mut r = Reader::open_path(path)?;
    let Some(page) = r
        .header()
        .pages
        .iter()
        .find(|p| p.name == page_name)
        .cloned()
    else {
        bail!("no {page_name} page");
    };
    let mut chunks = Vec::new();
    for c in r.scan()?.chunks {
        if c.header.kind == ChunkKind::Frames && c.header.page == page.id {
            chunks.push(r.read_frames(&c)?.data);
        }
    }
    Ok((page.size as usize, chunks))
}

fn xor_rows(frames: &[u8], size: usize) -> Vec<u8> {
    let mut out = frames.to_vec();
    for i in (1..frames.len() / size).rev() {
        for b in 0..size {
            out[i * size + b] ^= frames[(i - 1) * size + b];
        }
    }
    out
}

/// Byte-column layout: all frames' byte 0, then all frames' byte 1, ...
fn transpose(frames: &[u8], size: usize) -> Vec<u8> {
    let n = frames.len() / size;
    let mut out = vec![0u8; frames.len()];
    for i in 0..n {
        for b in 0..size {
            out[b * n + i] = frames[i * size + b];
        }
    }
    out
}

struct Variant {
    name: &'static str,
    xor: bool,
    transpose: bool,
    level: i32,
}

pub fn run(path: &Path) -> Result<()> {
    let variants = [
        Variant {
            name: "xor rows + zstd1 (current)",
            xor: true,
            transpose: false,
            level: 1,
        },
        Variant {
            name: "xor rows + zstd3",
            xor: true,
            transpose: false,
            level: 3,
        },
        Variant {
            name: "columns + zstd1",
            xor: false,
            transpose: true,
            level: 1,
        },
        Variant {
            name: "xor + columns + zstd1",
            xor: true,
            transpose: true,
            level: 1,
        },
        Variant {
            name: "xor + columns + zstd3",
            xor: true,
            transpose: true,
            level: 3,
        },
        Variant {
            name: "xor + columns + zstd6",
            xor: true,
            transpose: true,
            level: 6,
        },
        Variant {
            name: "xor + columns + zstd9",
            xor: true,
            transpose: true,
            level: 9,
        },
        Variant {
            name: "xor + columns + zstd19",
            xor: true,
            transpose: true,
            level: 19,
        },
    ];
    for page in ["physics", "graphics"] {
        let (size, chunks) = load_chunks(path, page)?;
        let raw: usize = chunks.iter().map(Vec::len).sum();
        if raw == 0 {
            continue;
        }
        println!(
            "{page}: {} chunks, {:.2} MB raw",
            chunks.len(),
            raw as f64 / 1e6
        );
        for v in &variants {
            let start = Instant::now();
            let mut stored = 0usize;
            for c in &chunks {
                let mut data = if v.xor { xor_rows(c, size) } else { c.clone() };
                if v.transpose {
                    data = transpose(&data, size);
                }
                stored += zstd::bulk::compress(&data, v.level)?.len();
            }
            let secs = start.elapsed().as_secs_f64();
            println!(
                "  {:<28} ratio {:>5.1}x  stored {:>7.3} MB  {:>6.0} MB/s",
                v.name,
                raw as f64 / stored as f64,
                stored as f64 / 1e6,
                raw as f64 / 1e6 / secs
            );
        }
    }
    Ok(())
}
