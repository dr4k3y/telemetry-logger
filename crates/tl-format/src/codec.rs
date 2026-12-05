//! Frame and event payload encoding (before compression).

use crate::Event;
use crate::bytes::{Cursor, PutLe};
use crate::error::{Result, corrupt, invalid_input};

/// Append the frames payload for `timestamps.len()` frames of `page_size`
/// bytes each: timestamp deltas, then frames XOR-ed with their predecessor.
pub(crate) fn encode_frames(
    out: &mut Vec<u8>,
    page_size: usize,
    timestamps: &[i64],
    frames: &[u8],
) {
    debug_assert_eq!(frames.len(), timestamps.len() * page_size);
    out.reserve(timestamps.len() * 8 + frames.len());

    let mut prev_ts = timestamps.first().copied().unwrap_or(0);
    for &ts in timestamps {
        out.put_u64(ts.wrapping_sub(prev_ts) as u64);
        prev_ts = ts;
    }

    // Byte columns: byte k of every frame (XOR-ed with the previous frame)
    // is stored contiguously. Each column is the time series of one byte of
    // one field, which compresses far better than whole frames in a row.
    let n = timestamps.len();
    let start = out.len();
    out.resize(start + frames.len(), 0);
    let cols = &mut out[start..];
    for (i, frame) in frames.chunks_exact(page_size).enumerate() {
        if i == 0 {
            for (b, &v) in frame.iter().enumerate() {
                cols[b * n] = v;
            }
        } else {
            let prev = &frames[(i - 1) * page_size..i * page_size];
            for (b, (&v, &p)) in frame.iter().zip(prev).enumerate() {
                cols[b * n + i] = v ^ p;
            }
        }
    }
}

/// Inverse of [`encode_frames`]. `version` 1 files store frames row by row.
pub(crate) fn decode_frames(
    raw: &[u8],
    page_size: usize,
    count: usize,
    first_ts: i64,
    version: u16,
) -> Result<(Vec<i64>, Vec<u8>)> {
    // `count` and `page_size` come from the file: never let them overflow.
    let expected = page_size
        .checked_add(8)
        .and_then(|per_frame| count.checked_mul(per_frame));
    if page_size == 0 || expected != Some(raw.len()) {
        return Err(corrupt("frames payload has unexpected length"));
    }
    let (ts_bytes, frame_bytes) = raw.split_at(count * 8);

    let mut timestamps = Vec::with_capacity(count);
    let mut ts = first_ts;
    for d in ts_bytes.as_chunks::<8>().0 {
        ts = ts.wrapping_add(u64::from_le_bytes(*d) as i64);
        timestamps.push(ts);
    }

    let mut frames = if version == 1 {
        frame_bytes.to_vec()
    } else {
        let mut rows = vec![0u8; frame_bytes.len()];
        for (b, col) in frame_bytes.chunks_exact(count.max(1)).enumerate() {
            for (i, &v) in col.iter().enumerate() {
                rows[i * page_size + b] = v;
            }
        }
        rows
    };
    for i in 1..count {
        let (done, rest) = frames.split_at_mut(i * page_size);
        let prev = &done[(i - 1) * page_size..];
        for (b, p) in rest[..page_size].iter_mut().zip(prev) {
            *b ^= p;
        }
    }
    Ok((timestamps, frames))
}

pub(crate) fn encode_events(out: &mut Vec<u8>, events: &[Event]) -> Result<()> {
    for e in events {
        out.put_i64(e.ts);
        out.put_u16(e.kind);
        out.put_bytes32(&e.data)?;
    }
    Ok(())
}

/// Smallest encoded event: ts (8) + kind (2) + data length (4).
const MIN_EVENT_LEN: usize = 14;

pub(crate) fn decode_events(raw: &[u8], count: usize) -> Result<Vec<Event>> {
    let mut c = Cursor::new(raw);
    // `count` comes from the chunk header, which the payload CRC does not
    // cover: never let it size an allocation beyond what the payload can hold.
    let mut events = Vec::with_capacity(count.min(raw.len() / MIN_EVENT_LEN));
    for _ in 0..count {
        let ts = c.i64()?;
        let kind = c.u16()?;
        let data = c.bytes32()?.to_vec();
        events.push(Event { ts, kind, data });
    }
    if c.remaining() != 0 {
        return Err(corrupt("trailing bytes in events payload"));
    }
    Ok(events)
}

/// Key/value list: u16 count, then each key as a u16-prefixed string and
/// each value as a u32-prefixed byte string.
pub(crate) fn encode_kv(out: &mut Vec<u8>, kv: &[(String, String)]) -> Result<()> {
    let count = u16::try_from(kv.len()).map_err(|_| invalid_input("too many entries"))?;
    out.put_u16(count);
    for (k, v) in kv {
        out.put_str16(k)?;
        out.put_bytes32(v.as_bytes())?;
    }
    Ok(())
}

pub(crate) fn decode_kv(raw: &[u8]) -> Result<Vec<(String, String)>> {
    let mut c = Cursor::new(raw);
    let kv = read_kv(&mut c)?;
    if c.remaining() != 0 {
        return Err(corrupt("trailing bytes in key/value payload"));
    }
    Ok(kv)
}

/// Key/value list at the cursor; bytes after it are left unread.
pub(crate) fn read_kv(c: &mut Cursor<'_>) -> Result<Vec<(String, String)>> {
    let n = c.u16()?;
    let mut kv = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let k = c.str16()?;
        let v = String::from_utf8(c.bytes32()?.to_vec()).map_err(|_| corrupt("invalid UTF-8"))?;
        kv.push((k, v));
    }
    Ok(kv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let page = 12;
        let ts = [100i64, 103, 107, 107, 200];
        let frames: Vec<u8> = (0..ts.len() * page).map(|i| (i * 7 % 251) as u8).collect();
        let mut raw = Vec::new();
        encode_frames(&mut raw, page, &ts, &frames);
        let (ts2, frames2) =
            decode_frames(&raw, page, ts.len(), ts[0], crate::FORMAT_VERSION).unwrap();
        assert_eq!(ts2, ts);
        assert_eq!(frames2, frames);
    }

    #[test]
    fn identical_frames_become_zeros() {
        let frame = [0xABu8; 16];
        let frames: Vec<u8> = frame.iter().chain(frame.iter()).copied().collect();
        let mut raw = Vec::new();
        encode_frames(&mut raw, 16, &[0, 1], &frames);
        // Columns of [frame0 byte, xor with frame0]: every second byte is zero.
        assert!(raw[16..].as_chunks::<2>().0.iter().all(|c| *c == [0xAB, 0]));
    }

    #[test]
    fn decodes_version_1_row_layout() {
        // v1: timestamp deltas, then frames row by row (XOR with previous).
        let mut raw = Vec::new();
        raw.extend_from_slice(&0u64.to_le_bytes());
        raw.extend_from_slice(&5u64.to_le_bytes());
        raw.extend_from_slice(&[1, 2, 3, 4]);
        raw.extend_from_slice(&[1 ^ 9, 2 ^ 8, 0, 0]);
        let (ts, frames) = decode_frames(&raw, 4, 2, 100, 1).unwrap();
        assert_eq!(ts, [100, 105]);
        assert_eq!(frames, [1, 2, 3, 4, 9, 8, 3, 4]);
    }

    #[test]
    fn overflowing_frame_count_is_rejected() {
        // count * (8 + page_size) == 2^64 wraps to 0 without checked arithmetic.
        assert!(decode_frames(&[], (1 << 33) - 8, 1 << 31, 0, 2).is_err());
        assert!(decode_frames(&[], usize::MAX, 1, 0, 2).is_err());
        assert!(decode_frames(&[0; 8], 0, 1, 0, 2).is_err(), "page size 0");
    }

    #[test]
    fn absurd_event_count_is_rejected_without_huge_allocation() {
        let mut raw = Vec::new();
        encode_events(
            &mut raw,
            &[Event {
                ts: 1,
                kind: 1,
                data: vec![],
            }],
        )
        .unwrap();
        assert!(decode_events(&raw, u32::MAX as usize).is_err());
    }

    #[test]
    fn events_round_trip() {
        let events = vec![
            Event {
                ts: 5,
                kind: 1,
                data: vec![],
            },
            Event {
                ts: 9,
                kind: 2,
                data: b"restart".to_vec(),
            },
        ];
        let mut raw = Vec::new();
        encode_events(&mut raw, &events).unwrap();
        assert_eq!(decode_events(&raw, 2).unwrap(), events);
    }

    #[test]
    fn kv_round_trip() {
        let kv = vec![
            ("frames.physics".to_string(), "999".to_string()),
            ("empty".to_string(), String::new()),
        ];
        let mut raw = Vec::new();
        encode_kv(&mut raw, &kv).unwrap();
        assert_eq!(decode_kv(&raw).unwrap(), kv);
    }

    #[test]
    fn kv_too_many_entries_is_rejected() {
        let kv = vec![(String::new(), String::new()); u16::MAX as usize + 1];
        let mut raw = Vec::new();
        let err = encode_kv(&mut raw, &kv).unwrap_err();
        assert!(matches!(err, crate::Error::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput));
    }

    #[test]
    fn kv_trailing_bytes_are_rejected() {
        let mut raw = Vec::new();
        encode_kv(&mut raw, &[("a".to_string(), "b".to_string())]).unwrap();
        raw.push(0);
        assert!(decode_kv(&raw).is_err());
    }
}
