use crate::bytes::{Cursor, PutLe};
use crate::error::{Result, corrupt};

pub(crate) const CHUNK_MAGIC: [u8; 4] = *b"TLCK";
/// Encoded size of [`ChunkHeader`].
pub const CHUNK_HEADER_LEN: usize = 40;
/// Sanity limits that protect the reader from absurd allocations on corrupt input.
pub(crate) const MAX_STORED_LEN: u32 = 64 << 20;
pub(crate) const MAX_RAW_LEN: u32 = 256 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkKind {
    /// Consecutive frames of one page.
    Frames,
    /// Discrete events.
    Events,
    /// Summary statistics, written on clean close.
    End,
}

impl ChunkKind {
    fn to_u8(self) -> u8 {
        match self {
            ChunkKind::Frames => 1,
            ChunkKind::Events => 2,
            ChunkKind::End => 3,
        }
    }

    fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(ChunkKind::Frames),
            2 => Ok(ChunkKind::Events),
            3 => Ok(ChunkKind::End),
            _ => Err(corrupt(format!("unknown chunk kind {v}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    None,
    Zstd,
}

impl Codec {
    fn to_u8(self) -> u8 {
        match self {
            Codec::None => 0,
            Codec::Zstd => 1,
        }
    }

    fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(Codec::None),
            1 => Ok(Codec::Zstd),
            _ => Err(corrupt(format!("unknown codec {v}"))),
        }
    }
}

/// Fixed-size header in front of every chunk payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkHeader {
    pub kind: ChunkKind,
    pub codec: Codec,
    /// Page id for `Frames` chunks, 0 otherwise.
    pub page: u16,
    /// Number of frames or events.
    pub count: u32,
    /// QPC timestamp of the first and last item.
    pub first_ts: i64,
    pub last_ts: i64,
    /// Payload size before and after compression.
    pub raw_len: u32,
    pub stored_len: u32,
    /// CRC32 of the stored (compressed) payload.
    pub crc: u32,
}

impl ChunkHeader {
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&CHUNK_MAGIC);
        out.put_u8(self.kind.to_u8());
        out.put_u8(self.codec.to_u8());
        out.put_u16(self.page);
        out.put_u32(self.count);
        out.put_i64(self.first_ts);
        out.put_i64(self.last_ts);
        out.put_u32(self.raw_len);
        out.put_u32(self.stored_len);
        out.put_u32(self.crc);
    }

    pub(crate) fn decode(buf: &[u8; CHUNK_HEADER_LEN]) -> Result<Self> {
        let mut c = Cursor::new(buf);
        if c.take(4)? != CHUNK_MAGIC {
            return Err(corrupt("bad chunk magic"));
        }
        let h = ChunkHeader {
            kind: ChunkKind::from_u8(c.u8()?)?,
            codec: Codec::from_u8(c.u8()?)?,
            page: c.u16()?,
            count: c.u32()?,
            first_ts: c.i64()?,
            last_ts: c.i64()?,
            raw_len: c.u32()?,
            stored_len: c.u32()?,
            crc: c.u32()?,
        };
        if h.stored_len > MAX_STORED_LEN || h.raw_len > MAX_RAW_LEN {
            return Err(corrupt("chunk too large"));
        }
        Ok(h)
    }
}
