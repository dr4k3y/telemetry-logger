//! Little-endian encoding helpers.

use crate::error::{Result, corrupt, invalid_input};

pub(crate) trait PutLe {
    fn put_u8(&mut self, v: u8);
    fn put_u16(&mut self, v: u16);
    fn put_u32(&mut self, v: u32);
    fn put_u64(&mut self, v: u64);
    fn put_i64(&mut self, v: i64);
    /// String with a u16 length prefix. Fails (writing nothing) if too long.
    fn put_str16(&mut self, s: &str) -> Result<()>;
    /// Byte string with a u32 length prefix. Fails (writing nothing) if too long.
    fn put_bytes32(&mut self, b: &[u8]) -> Result<()>;
}

/// Length for a u16 prefix, or an error if it does not fit.
pub(crate) fn len16(len: usize) -> Result<u16> {
    u16::try_from(len).map_err(|_| invalid_input(format!("{len} bytes is longer than 64 KiB")))
}

/// Length for a u32 prefix, or an error if it does not fit.
pub(crate) fn len32(len: usize) -> Result<u32> {
    u32::try_from(len).map_err(|_| invalid_input(format!("{len} bytes is longer than 4 GiB")))
}

impl PutLe for Vec<u8> {
    fn put_u8(&mut self, v: u8) {
        self.push(v);
    }
    fn put_u16(&mut self, v: u16) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_u32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_u64(&mut self, v: u64) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_i64(&mut self, v: i64) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_str16(&mut self, s: &str) -> Result<()> {
        let len = len16(s.len())?;
        self.put_u16(len);
        self.extend_from_slice(s.as_bytes());
        Ok(())
    }
    fn put_bytes32(&mut self, b: &[u8]) -> Result<()> {
        let len = len32(b.len())?;
        self.put_u32(len);
        self.extend_from_slice(b);
        Ok(())
    }
}

/// Bounds-checked little-endian reader over a byte slice.
pub(crate) struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(corrupt("unexpected end of data"));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("length checked"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }
    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }
    pub fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_le_bytes)
    }
    pub fn i64(&mut self) -> Result<i64> {
        self.array().map(i64::from_le_bytes)
    }
    pub fn str16(&mut self) -> Result<String> {
        let len = self.u16()? as usize;
        let b = self.take(len)?;
        String::from_utf8(b.to_vec()).map_err(|_| corrupt("invalid UTF-8 string"))
    }
    pub fn bytes32(&mut self) -> Result<&'a [u8]> {
        let len = self.u32()? as usize;
        self.take(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    fn is_invalid_input(e: &crate::Error) -> bool {
        matches!(e, crate::Error::Io(io) if io.kind() == ErrorKind::InvalidInput)
    }

    #[test]
    fn str16_longest_string_round_trips() {
        let s = "x".repeat(u16::MAX as usize);
        let mut out = Vec::new();
        out.put_str16(&s).unwrap();
        assert_eq!(Cursor::new(&out).str16().unwrap(), s);
    }

    #[test]
    fn str16_too_long_is_rejected_without_writing() {
        let mut out = Vec::new();
        let err = out
            .put_str16(&"x".repeat(u16::MAX as usize + 1))
            .unwrap_err();
        assert!(is_invalid_input(&err));
        assert!(out.is_empty());
    }

    #[test]
    fn bytes32_length_limit() {
        assert_eq!(len32(u32::MAX as usize).unwrap(), u32::MAX);
        #[cfg(target_pointer_width = "64")]
        assert!(is_invalid_input(&len32(u32::MAX as usize + 1).unwrap_err()));
    }
}
