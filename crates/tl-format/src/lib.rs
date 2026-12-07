//! The `.tlr` telemetry recording format.
//!
//! A recording stores raw copies of game shared-memory pages ("frames") with
//! QPC timestamps. Decoding into channels happens offline, so the logger
//! does as little work as possible while the game runs, and recordings stay
//! re-decodable if a layout turns out to be wrong.
//!
//! ```text
//! file   := header chunk*
//! header := "TLR1" version:u16 body_len:u32 body crc32(body):u32
//! chunk  := ChunkHeader (40 B) payload
//! ```
//!
//! All integers are little-endian. Every chunk is self-contained (the first
//! frame of a chunk is stored as-is), so a file cut short by a crash is
//! readable up to its last complete chunk. A clean close writes an `End`
//! chunk with summary statistics.
//!
//! Frames payload (before compression), version 2:
//! `count × u64` timestamp deltas (first one relative to `first_ts`), then the
//! frame bytes XOR-ed with the previous frame (unchanged bytes become zeros)
//! and stored as byte columns: byte 0 of every frame, then byte 1, ... Each
//! column is the time series of one byte of one field, which compresses
//! ~25 % better than row order on real telemetry. Version 1 used row order.

mod bytes;
mod chunk;
mod codec;
mod error;
mod header;
mod reader;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;
mod writer;

pub use chunk::{CHUNK_HEADER_LEN, ChunkHeader, ChunkKind, Codec};
pub use error::{Error, Result};
pub use header::{Header, PageInfo};
pub use reader::{ChunkRef, Frames, Reader, Scan};
pub use writer::Writer;

/// File magic.
pub const MAGIC: [u8; 4] = *b"TLR1";
/// Current format version.
pub const FORMAT_VERSION: u16 = 2;
/// File extension of recordings.
pub const EXTENSION: &str = "tlr";
/// Oldest version the reader still understands (v1: frames stored row by row).
pub const MIN_READ_VERSION: u16 = 1;

/// A discrete event recorded alongside frames (status change, marker, ...).
/// Event kinds are defined by the producer; the format only stores them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// QPC timestamp.
    pub ts: i64,
    pub kind: u16,
    pub data: Vec<u8>,
}

/// Well-known metadata keys stored in the header.
pub mod meta {
    pub const GAME: &str = "game";
    pub const GAME_BUILD: &str = "game_build";
    pub const LAYOUT: &str = "layout";
    pub const APP_VERSION: &str = "app_version";
    pub const CAR: &str = "car";
    pub const TRACK: &str = "track";
    /// Car class, when the logger knew it at the start (older files lack it).
    pub const CLASS: &str = "class";

    /// Key of the reduced recording rate of a page (frames per second, set
    /// only when frames of the page were skipped on purpose).
    pub fn record_rate(page: &str) -> String {
        format!("record_rate_hz.{page}")
    }
}
