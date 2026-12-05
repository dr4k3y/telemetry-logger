use std::io::{self, Write};

use crate::chunk::{CHUNK_HEADER_LEN, ChunkHeader, ChunkKind, Codec, MAX_RAW_LEN};
use crate::error::{Result, invalid_input};
use crate::{Event, Header, codec};

/// Streaming `.tlr` writer.
///
/// Scratch buffers are reused between chunks, so once warmed up the writer
/// does not allocate. Wrap the output in a `BufWriter` (or write whole chunks
/// at a time) to keep the number of system calls low.
pub struct Writer<W: Write> {
    out: W,
    compressor: zstd::bulk::Compressor<'static>,
    page_sizes: Vec<(u16, usize)>,
    raw: Vec<u8>,
    stored: Vec<u8>,
    chunk_header: Vec<u8>,
    bytes_written: u64,
}

impl<W: Write> Writer<W> {
    /// Write the file header and return a writer for chunks.
    ///
    /// `zstd_level`: 1 is fastest; higher levels trade CPU for smaller files.
    pub fn new(mut out: W, header: &Header, zstd_level: i32) -> Result<Self> {
        let bytes_written = header.write_to(&mut out)?;
        Ok(Self {
            out,
            compressor: zstd::bulk::Compressor::new(zstd_level)?,
            page_sizes: header
                .pages
                .iter()
                .map(|p| (p.id, p.size as usize))
                .collect(),
            raw: Vec::new(),
            stored: Vec::new(),
            chunk_header: Vec::with_capacity(CHUNK_HEADER_LEN),
            bytes_written,
        })
    }

    /// Total bytes written so far (header and chunks).
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Write one chunk with consecutive frames of `page`.
    ///
    /// `frames` holds `timestamps.len()` frames back to back.
    pub fn write_frames(&mut self, page: u16, timestamps: &[i64], frames: &[u8]) -> Result<()> {
        let (Some(&first), Some(&last)) = (timestamps.first(), timestamps.last()) else {
            return Ok(());
        };
        let size = self
            .page_sizes
            .iter()
            .find(|(id, _)| *id == page)
            .map(|&(_, size)| size)
            .ok_or_else(|| invalid_input(format!("page {page} is not declared in the header")))?;
        if frames.len() != timestamps.len() * size {
            return Err(invalid_input(
                "frames length does not match timestamps × page size",
            ));
        }
        self.raw.clear();
        codec::encode_frames(&mut self.raw, size, timestamps, frames);
        self.emit(ChunkKind::Frames, page, timestamps.len(), first, last)
    }

    /// Write one chunk of events.
    pub fn write_events(&mut self, events: &[Event]) -> Result<()> {
        let (Some(first), Some(last)) = (events.first(), events.last()) else {
            return Ok(());
        };
        let (first, last) = (first.ts, last.ts);
        self.raw.clear();
        codec::encode_events(&mut self.raw, events)?;
        self.emit(ChunkKind::Events, 0, events.len(), first, last)
    }

    /// Flush buffered data to the underlying writer.
    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// Access the underlying writer (e.g. to `sync_data` a file).
    pub fn get_ref(&self) -> &W {
        &self.out
    }

    /// Write the `End` chunk with summary `stats`, flush and return the output.
    pub fn finish(mut self, stats: &[(String, String)]) -> Result<W> {
        self.raw.clear();
        codec::encode_kv(&mut self.raw, stats)?;
        self.emit(ChunkKind::End, 0, stats.len(), 0, 0)?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn emit(
        &mut self,
        kind: ChunkKind,
        page: u16,
        count: usize,
        first_ts: i64,
        last_ts: i64,
    ) -> Result<()> {
        // Checked before anything is written, so a failed chunk leaves no bytes behind.
        let count = chunk_count(self.raw.len(), count)?;

        self.stored.clear();
        self.stored
            .reserve(zstd::zstd_safe::compress_bound(self.raw.len()));
        let compressed_len = self
            .compressor
            .compress_to_buffer(&self.raw[..], &mut self.stored)?;
        let (codec, payload) = if compressed_len < self.raw.len() {
            (Codec::Zstd, &self.stored[..])
        } else {
            (Codec::None, &self.raw[..])
        };

        let header = ChunkHeader {
            kind,
            codec,
            page,
            count,
            first_ts,
            last_ts,
            raw_len: self.raw.len() as u32,
            stored_len: payload.len() as u32,
            crc: crc32fast::hash(payload),
        };
        self.chunk_header.clear();
        header.encode(&mut self.chunk_header);
        self.out.write_all(&self.chunk_header)?;
        self.out.write_all(payload)?;
        self.bytes_written += (self.chunk_header.len() + payload.len()) as u64;
        Ok(())
    }
}

/// Checks a chunk against the format limits and returns its item count.
fn chunk_count(raw_len: usize, count: usize) -> Result<u32> {
    if raw_len > MAX_RAW_LEN as usize {
        return Err(invalid_input("chunk too large; flush more often"));
    }
    u32::try_from(count).map_err(|_| invalid_input("too many items in one chunk"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, PageInfo};
    use std::io::Cursor;

    fn header() -> Header {
        Header {
            qpc_frequency: 10_000_000,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: vec![PageInfo {
                id: 1,
                name: "physics".into(),
                size: 4,
            }],
            meta: vec![],
        }
    }

    fn is_invalid_input(e: &Error) -> bool {
        matches!(e, Error::Io(io) if io.kind() == io::ErrorKind::InvalidInput)
    }

    #[test]
    fn chunk_limits() {
        assert_eq!(chunk_count(MAX_RAW_LEN as usize, 7).unwrap(), 7);
        assert!(is_invalid_input(
            &chunk_count(MAX_RAW_LEN as usize + 1, 7).unwrap_err()
        ));
        #[cfg(target_pointer_width = "64")]
        assert!(is_invalid_input(
            &chunk_count(0, u32::MAX as usize + 1).unwrap_err()
        ));
    }

    #[test]
    fn finish_with_bad_stats_is_rejected() {
        let w = Writer::new(Cursor::new(Vec::new()), &header(), 1).unwrap();
        let stats = vec![("k".repeat(70_000), "v".to_string())];
        let err = w.finish(&stats).unwrap_err();
        assert!(is_invalid_input(&err));
    }
}
