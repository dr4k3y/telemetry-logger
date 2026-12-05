//! Steps every game decoder repeats when it opens a recording: checking the
//! game and layout, finding pages, and decoding the channel page.

use anyhow::{Context, Result, bail};
use tl_format::{ChunkKind, ChunkRef, Frames, Header, meta};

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

    /// Seconds since the recording start of every frame added so far.
    pub fn frame_t(&self) -> &[f64] {
        &self.frame_t
    }

    /// Frame times, chunks and preloaded columns.
    pub fn finish(self) -> (Vec<f64>, Vec<ChunkRef>, Columns) {
        let columns = self.wanted.into_iter().zip(self.columns).collect();
        (self.frame_t, self.chunks, columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::ValueKind;
    use tl_format::{ChunkHeader, Codec, PageInfo};

    fn header(pages: &[(&str, u16, u32)], entries: &[(&str, &str)]) -> Header {
        Header {
            qpc_frequency: 1000,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: pages
                .iter()
                .map(|&(name, id, size)| PageInfo {
                    id,
                    name: name.to_string(),
                    size,
                })
                .collect(),
            meta: entries
                .iter()
                .map(|&(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn check_game_accepts_matching_game_and_layout() {
        let h = header(&[], &[("game", "acr"), ("layout", "acr-1")]);
        assert!(check_game(&h, "acr", "acr-1").is_ok());
    }

    #[test]
    fn check_game_reports_wrong_and_missing_values() {
        let h = header(&[], &[("game", "lmu"), ("layout", "acr-1")]);
        let err = check_game(&h, "acr", "acr-1").unwrap_err();
        assert_eq!(
            err.to_string(),
            "unsupported recording (game lmu, layout acr-1)"
        );

        let h = header(&[], &[("game", "acr")]);
        let err = check_game(&h, "acr", "acr-1").unwrap_err();
        assert_eq!(
            err.to_string(),
            "unsupported recording (game acr, layout ?)"
        );

        let h = header(&[], &[]);
        let err = check_game(&h, "acr", "acr-1").unwrap_err();
        assert_eq!(err.to_string(), "unsupported recording (game ?, layout ?)");
    }

    #[test]
    fn page_id_finds_page_of_expected_size() {
        let h = header(&[("physics", 3, 12), ("graphics", 4, 8)], &[]);
        assert_eq!(page_id(&h, "physics", 12).unwrap(), 3);
        assert_eq!(page_id(&h, "graphics", 8).unwrap(), 4);
    }

    #[test]
    fn page_id_reports_missing_page() {
        let h = header(&[("physics", 3, 12)], &[]);
        let err = page_id(&h, "graphics", 8).unwrap_err();
        assert_eq!(err.to_string(), "no graphics page in the recording");
    }

    #[test]
    fn page_id_reports_wrong_size() {
        let h = header(&[("physics", 3, 10)], &[]);
        let err = page_id(&h, "physics", 12).unwrap_err();
        assert_eq!(err.to_string(), "physics page has 10 bytes, expected 12");
    }

    #[test]
    fn preloader_keeps_frame_times_values_and_chunks() {
        let channel = Channel {
            page: "p",
            group: "g",
            name: "v".into(),
            offset: 0,
            kind: ValueKind::U8,
            unit: "",
            scale: 1.0,
            add: 0.0,
        };
        let chunk = ChunkRef {
            offset: 0,
            header: ChunkHeader {
                kind: ChunkKind::Frames,
                codec: Codec::None,
                page: 7,
                count: 2,
                first_ts: 0,
                last_ts: 0,
                raw_len: 18,
                stored_len: 18,
                crc: 0,
            },
        };
        let frames = Frames {
            page: 7,
            page_size: 1,
            timestamps: vec![1000, 2000],
            data: vec![5, 9],
        };
        let h = header(&[], &[]);
        let channels = [channel];
        let mut p = Preloader::new(
            &channels,
            &["v".to_string(), "missing".to_string()],
            7,
            &[chunk],
        );
        p.add(&channels, &h, &chunk, &frames);
        assert_eq!(p.frame_t(), &[1.0, 2.0]);
        let (frame_t, chunks, columns) = p.finish();
        assert_eq!(frame_t, vec![1.0, 2.0]);
        assert_eq!(chunks, vec![chunk]);
        assert_eq!(columns, vec![(0, vec![5.0, 9.0])]);
    }
}
