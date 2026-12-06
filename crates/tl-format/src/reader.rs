use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use crate::chunk::{CHUNK_HEADER_LEN, ChunkHeader, ChunkKind, Codec};
use crate::error::{Result, corrupt};
use crate::{Event, Header, codec};

/// Location of a chunk inside a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRef {
    /// File offset of the payload.
    pub offset: u64,
    pub header: ChunkHeader,
}

/// Result of scanning a file's chunk headers.
#[derive(Debug, Clone)]
pub struct Scan {
    pub chunks: Vec<ChunkRef>,
    /// An `End` chunk was found: the recording was closed cleanly.
    pub complete: bool,
    /// Why scanning stopped before the end of the file, if it did
    /// (typically a chunk cut short by a crash or power loss).
    pub damaged_tail: Option<String>,
}

/// Decoded frames of one chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frames {
    pub page: u16,
    pub page_size: usize,
    /// QPC timestamp of each frame.
    pub timestamps: Vec<i64>,
    /// Frames back to back.
    pub data: Vec<u8>,
}

impl Frames {
    pub fn len(&self) -> usize {
        self.timestamps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.timestamps.is_empty()
    }

    pub fn frame(&self, i: usize) -> &[u8] {
        &self.data[i * self.page_size..(i + 1) * self.page_size]
    }

    /// `(timestamp, frame bytes)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (i64, &[u8])> {
        self.timestamps
            .iter()
            .copied()
            .zip(self.data.chunks_exact(self.page_size))
    }
}

/// `.tlr` reader with random access to chunks.
pub struct Reader<R: Read + Seek> {
    inner: R,
    header: Header,
    data_start: u64,
    file_len: u64,
    version: u16,
    /// Created on the first compressed payload: header-only reads (folder
    /// listings) never allocate a zstd context.
    decompressor: Option<zstd::bulk::Decompressor<'static>>,
}

impl Reader<BufReader<File>> {
    pub fn open_path(path: impl AsRef<Path>) -> Result<Self> {
        Self::new(BufReader::new(File::open(path)?))
    }
}

impl<R: Read + Seek> Reader<R> {
    pub fn new(mut inner: R) -> Result<Self> {
        let file_len = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;
        let (header, data_start, version) = Header::read_from(&mut inner)?;
        Ok(Self {
            inner,
            header,
            data_start,
            file_len,
            version,
            decompressor: None,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Walk all chunk headers. Never fails on a damaged tail: it reports it in
    /// [`Scan::damaged_tail`] and returns every chunk before it.
    pub fn scan(&mut self) -> Result<Scan> {
        let mut chunks = Vec::new();
        let mut pos = self.data_start;
        let mut complete = false;
        let mut damaged_tail = None;

        while pos < self.file_len {
            if self.file_len - pos < CHUNK_HEADER_LEN as u64 {
                damaged_tail = Some(format!("incomplete chunk header at offset {pos}"));
                break;
            }
            self.inner.seek(SeekFrom::Start(pos))?;
            let mut buf = [0u8; CHUNK_HEADER_LEN];
            self.inner.read_exact(&mut buf)?;
            let header = match ChunkHeader::decode(&buf) {
                Ok(h) => h,
                Err(e) => {
                    damaged_tail = Some(format!("at offset {pos}: {e}"));
                    break;
                }
            };
            let offset = pos + CHUNK_HEADER_LEN as u64;
            let end = offset + u64::from(header.stored_len);
            if end > self.file_len {
                damaged_tail = Some(format!("incomplete chunk payload at offset {pos}"));
                break;
            }
            chunks.push(ChunkRef { offset, header });
            pos = end;
            if header.kind == ChunkKind::End {
                complete = true;
                break;
            }
        }
        Ok(Scan {
            chunks,
            complete,
            damaged_tail,
        })
    }

    /// Read, verify and decompress a chunk payload.
    pub fn read_payload(&mut self, chunk: &ChunkRef) -> Result<Vec<u8>> {
        let h = &chunk.header;
        self.inner.seek(SeekFrom::Start(chunk.offset))?;
        let mut stored = vec![0u8; h.stored_len as usize];
        self.inner.read_exact(&mut stored)?;
        if crc32fast::hash(&stored) != h.crc {
            return Err(corrupt(format!(
                "chunk checksum mismatch at offset {}",
                chunk.offset
            )));
        }
        let raw = match h.codec {
            Codec::None => stored,
            Codec::Zstd => {
                // The writer records the size in the frame. A different claim
                // in the header is corrupt, and must not drive the allocation.
                if let Ok(Some(n)) = zstd::zstd_safe::get_frame_content_size(&stored)
                    && n != u64::from(h.raw_len)
                {
                    return Err(corrupt("chunk raw size does not match its zstd frame"));
                }
                let d = match &mut self.decompressor {
                    Some(d) => d,
                    slot @ None => slot.insert(zstd::bulk::Decompressor::new()?),
                };
                d.decompress(&stored, h.raw_len as usize)?
            }
        };
        if raw.len() != h.raw_len as usize {
            return Err(corrupt("decompressed size mismatch"));
        }
        Ok(raw)
    }

    pub fn read_frames(&mut self, chunk: &ChunkRef) -> Result<Frames> {
        let h = chunk.header;
        if h.kind != ChunkKind::Frames {
            return Err(corrupt("not a frames chunk"));
        }
        let page_size = self
            .header
            .page(h.page)
            .ok_or_else(|| corrupt(format!("chunk refers to unknown page {}", h.page)))?
            .size as usize;
        let raw = self.read_payload(chunk)?;
        let (timestamps, data) =
            codec::decode_frames(&raw, page_size, h.count as usize, h.first_ts, self.version)?;
        Ok(Frames {
            page: h.page,
            page_size,
            timestamps,
            data,
        })
    }

    pub fn read_events(&mut self, chunk: &ChunkRef) -> Result<Vec<Event>> {
        if chunk.header.kind != ChunkKind::Events {
            return Err(corrupt("not an events chunk"));
        }
        let raw = self.read_payload(chunk)?;
        codec::decode_events(&raw, chunk.header.count as usize)
    }

    /// Summary statistics stored in the `End` chunk.
    pub fn read_end_stats(&mut self, chunk: &ChunkRef) -> Result<Vec<(String, String)>> {
        if chunk.header.kind != ChunkKind::End {
            return Err(corrupt("not an end chunk"));
        }
        let raw = self.read_payload(chunk)?;
        codec::decode_kv(&raw)
    }
}
