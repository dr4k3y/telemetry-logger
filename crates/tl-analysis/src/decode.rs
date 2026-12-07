//! Steps every game decoder repeats when it opens a recording: checking the
//! game and layout, finding pages, reading the chunks and decoding the
//! channel page.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use anyhow::{Context, Result, bail};
use tl_format::{ChunkKind, ChunkRef, Event, Frames, Header, Reader, meta};

use crate::channel::Channel;
use crate::recording::{Columns, column, frame_count};

/// Fails unless the recording is of game `game` with layout `layout`.
pub fn check_game(header: &Header, game: &str, layout: &str) -> Result<()> {
    match (header.meta(meta::GAME), header.meta(meta::LAYOUT)) {
        (Some(g), Some(l)) if g == game && l == layout => Ok(()),
        (g, l) => bail!(
            "unsupported recording (game {}, layout {})",
            g.unwrap_or("?"),
            l.unwrap_or("?")
        ),
    }
}

/// Id of the page called `name`. Fails if the recording has no such page
/// or if its frames are not `size` bytes.
pub fn page_id(header: &Header, name: &str, size: usize) -> Result<u16> {
    let info = header
        .pages
        .iter()
        .find(|p| p.name == name)
        .with_context(|| format!("no {name} page in the recording"))?;
    if info.size as usize != size {
        bail!("{name} page has {} bytes, expected {size}", info.size);
    }
    Ok(info.id)
}

/// Collects the channel page of a recording while the decoder reads its
/// chunks: frame times, the preloaded channel values and the chunk refs.
pub struct Preloader {
    wanted: Vec<usize>,
    columns: Vec<Vec<f32>>,
    frame_t: Vec<f64>,
    chunks: Vec<ChunkRef>,
}

impl Preloader {
    /// Picks the `preload` channels and sizes the columns from the frames
    /// chunks of `page` in `scan_chunks`.
    pub fn new(
        channels: &[Channel],
        preload: &[String],
        page: u16,
        scan_chunks: &[ChunkRef],
    ) -> Self {
        let wanted: Vec<usize> = preload
            .iter()
            .filter_map(|n| channels.iter().position(|c| &c.name == n))
            .collect();
        // Capacity of everything with one value per channel-page frame.
        let page_chunks: Vec<ChunkRef> = scan_chunks
            .iter()
            .filter(|c| c.header.kind == ChunkKind::Frames && c.header.page == page)
            .copied()
            .collect();
        let n_frames = frame_count(&page_chunks);
        Self {
            columns: wanted.iter().map(|_| column(n_frames)).collect(),
            wanted,
            frame_t: column(n_frames),
            chunks: Vec::new(),
        }
    }

    /// Adds one frames chunk of the channel page.
    pub fn add(
        &mut self,
        channels: &[Channel],
        header: &Header,
        chunk: &ChunkRef,
        frames: &Frames,
    ) {
        self.frame_t
            .extend(frames.timestamps.iter().map(|&ts| header.seconds(ts)));
        for (&ci, v) in self.wanted.iter().zip(&mut self.columns) {
            let ch = &channels[ci];
            v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
        }
        self.chunks.push(*chunk);
    }

    /// Frame times, chunks and preloaded columns.
    pub fn finish(self) -> (Vec<f64>, Vec<ChunkRef>, Columns) {
        let columns = self.wanted.into_iter().zip(self.columns).collect();
        (self.frame_t, self.chunks, columns)
    }
}

/// Opens `path` and checks that it is a recording of `game` with `layout`.
pub fn open_checked(path: &Path, game: &str, layout: &str) -> Result<Reader<BufReader<File>>> {
    let r = Reader::open_path(path).with_context(|| format!("cannot open {}", path.display()))?;
    check_game(r.header(), game, layout)?;
    Ok(r)
}

/// What [`scan_pages`] collects from a recording.
pub struct Scanned {
    /// Seconds of each frame of the channel page.
    pub frame_t: Vec<f64>,
    /// Frames chunks of the channel page.
    pub chunks: Vec<ChunkRef>,
    /// The preloaded channel columns.
    pub preloaded: Columns,
    /// Events of all chunks, in file order.
    pub events: Vec<Event>,
    /// Why the file ends early, if it does.
    pub damaged_tail: Option<String>,
}

/// Reads all chunks of a recording in file order. The frames chunks of the
/// channel page `main_page` feed a [`Preloader`] (channels from `channels`,
/// those named in `preload`); events are collected. Frames chunks of the
/// channel page and of `extra_pages` are given to `on_frames` as
/// `(page, header, frames)`. Chunks of other pages are not decompressed.
pub fn scan_pages<R: Read + Seek>(
    r: &mut Reader<R>,
    channels: &[Channel],
    preload: &[String],
    main_page: u16,
    extra_pages: &[u16],
    mut on_frames: impl FnMut(u16, &Header, &Frames),
) -> Result<Scanned> {
    let header = r.header().clone();
    let scan = r.scan()?;
    let mut preloader = Preloader::new(channels, preload, main_page, &scan.chunks);
    let mut events = Vec::new();
    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames
                if c.header.page == main_page || extra_pages.contains(&c.header.page) =>
            {
                let frames = r.read_frames(c)?;
                on_frames(c.header.page, &header, &frames);
                if c.header.page == main_page {
                    preloader.add(channels, &header, c, &frames);
                }
            }
            ChunkKind::Events => events.extend(r.read_events(c)?),
            _ => {}
        }
    }
    let (frame_t, chunks, preloaded) = preloader.finish();
    Ok(Scanned {
        frame_t,
        chunks,
        preloaded,
        events,
        damaged_tail: scan.damaged_tail,
    })
}

#[cfg(test)]
mod tests;
