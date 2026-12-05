use std::io::{Read, Write};

use crate::bytes::{Cursor, PutLe};
use crate::error::{Error, Result, corrupt, invalid_input};
use crate::{FORMAT_VERSION, MAGIC, MIN_READ_VERSION, codec};

/// Upper bound for the header body, to reject garbage before allocating.
const MAX_HEADER_LEN: u32 = 1 << 20;

/// A shared-memory page recorded in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageInfo {
    /// Identifier used by frame chunks.
    pub id: u16,
    /// Producer-defined name (e.g. `physics`).
    pub name: String,
    /// Size of one frame in bytes.
    pub size: u32,
}

/// Recording header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// QPC ticks per second; converts frame timestamps to time.
    pub qpc_frequency: u64,
    /// QPC value at the start of the recording.
    pub start_qpc: i64,
    /// Wall-clock start of the recording, milliseconds since the Unix epoch (UTC).
    pub start_unix_ms: i64,
    pub pages: Vec<PageInfo>,
    /// Free-form metadata (see [`crate::meta`] for well-known keys).
    pub meta: Vec<(String, String)>,
}

impl Header {
    pub fn page(&self, id: u16) -> Option<&PageInfo> {
        self.pages.iter().find(|p| p.id == id)
    }

    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Convert a QPC timestamp to seconds since the start of the recording.
    pub fn seconds(&self, ts: i64) -> f64 {
        // Wrapping: timestamps come from the file and must not overflow.
        ts.wrapping_sub(self.start_qpc) as f64 / self.qpc_frequency as f64
    }

    pub(crate) fn write_to(&self, out: &mut impl Write) -> Result<u64> {
        let mut body = Vec::with_capacity(256);
        body.put_u64(self.qpc_frequency);
        body.put_i64(self.start_qpc);
        body.put_i64(self.start_unix_ms);
        let page_count =
            u16::try_from(self.pages.len()).map_err(|_| invalid_input("too many pages"))?;
        body.put_u16(page_count);
        for p in &self.pages {
            body.put_u16(p.id);
            body.put_u32(p.size);
            body.put_str16(&p.name)?;
        }
        // Metadata is the last part of the body.
        codec::encode_kv(&mut body, &self.meta)?;

        let mut buf = Vec::with_capacity(body.len() + 14);
        buf.extend_from_slice(&MAGIC);
        buf.put_u16(FORMAT_VERSION);
        buf.put_u32(body.len() as u32);
        buf.extend_from_slice(&body);
        buf.put_u32(crc32fast::hash(&body));
        out.write_all(&buf)?;
        Ok(buf.len() as u64)
    }

    /// Read the header; returns it, its encoded length in bytes and the
    /// file's format version.
    pub(crate) fn read_from(input: &mut impl Read) -> Result<(Self, u64, u16)> {
        let mut fixed = [0u8; 10];
        input.read_exact(&mut fixed)?;
        if fixed[..4] != MAGIC {
            return Err(Error::BadMagic);
        }
        let version = u16::from_le_bytes([fixed[4], fixed[5]]);
        if !(MIN_READ_VERSION..=FORMAT_VERSION).contains(&version) {
            return Err(Error::UnsupportedVersion(version));
        }
        let body_len = u32::from_le_bytes(fixed[6..10].try_into().expect("4 bytes"));
        if body_len > MAX_HEADER_LEN {
            return Err(corrupt("header too large"));
        }
        let mut body = vec![0u8; body_len as usize + 4];
        input.read_exact(&mut body)?;
        let (body, crc) = body.split_at(body_len as usize);
        if crc32fast::hash(body) != u32::from_le_bytes(crc.try_into().expect("4 bytes")) {
            return Err(corrupt("header checksum mismatch"));
        }

        let mut c = Cursor::new(body);
        let qpc_frequency = c.u64()?;
        let start_qpc = c.i64()?;
        let start_unix_ms = c.i64()?;
        let page_count = c.u16()?;
        let mut pages = Vec::with_capacity(page_count as usize);
        for _ in 0..page_count {
            let id = c.u16()?;
            let size = c.u32()?;
            let name = c.str16()?;
            pages.push(PageInfo { id, name, size });
        }
        // Bytes after the metadata are ignored, as they always were.
        let meta = codec::read_kv(&mut c)?;
        if qpc_frequency == 0 {
            return Err(corrupt("zero QPC frequency"));
        }
        let header = Header {
            qpc_frequency,
            start_qpc,
            start_unix_ms,
            pages,
            meta,
        };
        Ok((header, 10 + u64::from(body_len) + 4, version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Header {
        Header {
            qpc_frequency: 10_000_000,
            start_qpc: 1,
            start_unix_ms: 2,
            pages: vec![PageInfo {
                id: 1,
                name: "physics".into(),
                size: 4,
            }],
            meta: vec![("game".into(), "acr".into())],
        }
    }

    #[test]
    fn header_round_trip() {
        let h = sample();
        let mut buf = Vec::new();
        let len = h.write_to(&mut buf).unwrap();
        assert_eq!(len, buf.len() as u64);
        let (back, read_len, version) = Header::read_from(&mut buf.as_slice()).unwrap();
        assert_eq!(back, h);
        assert_eq!(read_len, len);
        assert_eq!(version, FORMAT_VERSION);
    }

    #[test]
    fn too_long_meta_key_is_rejected() {
        let h = Header {
            meta: vec![("k".repeat(70_000), "v".into())],
            ..sample()
        };
        let mut buf = Vec::new();
        let err = h.write_to(&mut buf).unwrap_err();
        assert!(matches!(err, Error::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput));
    }

    #[test]
    fn trailing_bytes_after_metadata_are_ignored() {
        let mut buf = Vec::new();
        sample().write_to(&mut buf).unwrap();
        // Same header with one extra byte in the body and a matching checksum.
        let body_len = u32::from_le_bytes(buf[6..10].try_into().unwrap()) as usize;
        let mut body = buf[10..10 + body_len].to_vec();
        body.push(0);
        let mut edited = buf[..6].to_vec();
        edited.extend_from_slice(&(body.len() as u32).to_le_bytes());
        edited.extend_from_slice(&body);
        edited.extend_from_slice(&crc32fast::hash(&body).to_le_bytes());
        let (back, ..) = Header::read_from(&mut edited.as_slice()).unwrap();
        assert_eq!(back, sample());
    }
}
