//! Frame and event payload encoding (before compression).

use crate::Event;
use crate::bytes::{Cursor, PutLe};
use crate::error::{Result, corrupt};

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

    let mut prev: Option<&[u8]> = None;
    for frame in frames.chunks_exact(page_size) {
        match prev {
            None => out.extend_from_slice(frame),
            Some(p) => out.extend(frame.iter().zip(p).map(|(a, b)| a ^ b)),
        }
        prev = Some(frame);
    }
}

/// Inverse of [`encode_frames`].
pub(crate) fn decode_frames(
    raw: &[u8],
    page_size: usize,
    count: usize,
    first_ts: i64,
) -> Result<(Vec<i64>, Vec<u8>)> {
    if page_size == 0 || raw.len() != count * (8 + page_size) {
        return Err(corrupt("frames payload has unexpected length"));
    }
    let (ts_bytes, frame_bytes) = raw.split_at(count * 8);

    let mut timestamps = Vec::with_capacity(count);
    let mut ts = first_ts;
    for d in ts_bytes.chunks_exact(8) {
        ts = ts.wrapping_add(u64::from_le_bytes(d.try_into().expect("8 bytes")) as i64);
        timestamps.push(ts);
    }

    let mut frames = frame_bytes.to_vec();
    for i in 1..count {
        let (done, rest) = frames.split_at_mut(i * page_size);
        let prev = &done[(i - 1) * page_size..];
        for (b, p) in rest[..page_size].iter_mut().zip(prev) {
            *b ^= p;
        }
    }
    Ok((timestamps, frames))
}

pub(crate) fn encode_events(out: &mut Vec<u8>, events: &[Event]) {
    for e in events {
        out.put_i64(e.ts);
        out.put_u16(e.kind);
        out.put_bytes32(&e.data);
    }
}

pub(crate) fn decode_events(raw: &[u8], count: usize) -> Result<Vec<Event>> {
    let mut c = Cursor::new(raw);
    let mut events = Vec::with_capacity(count);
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

pub(crate) fn encode_kv(out: &mut Vec<u8>, kv: &[(String, String)]) {
    out.put_u16(u16::try_from(kv.len()).expect("too many entries"));
    for (k, v) in kv {
        out.put_str16(k);
        out.put_bytes32(v.as_bytes());
    }
}

pub(crate) fn decode_kv(raw: &[u8]) -> Result<Vec<(String, String)>> {
    let mut c = Cursor::new(raw);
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
        let (ts2, frames2) = decode_frames(&raw, page, ts.len(), ts[0]).unwrap();
        assert_eq!(ts2, ts);
        assert_eq!(frames2, frames);
    }

    #[test]
    fn identical_frames_become_zeros() {
        let frame = [0xABu8; 16];
        let frames: Vec<u8> = frame.iter().chain(frame.iter()).copied().collect();
        let mut raw = Vec::new();
        encode_frames(&mut raw, 16, &[0, 1], &frames);
        assert!(raw[16 + 16..].iter().all(|&b| b == 0));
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
        encode_events(&mut raw, &events);
        assert_eq!(decode_events(&raw, 2).unwrap(), events);
    }
}
