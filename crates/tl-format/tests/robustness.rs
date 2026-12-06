//! The viewer opens files it did not write: whatever the bytes, the reader
//! must return an error, never panic (release builds abort on a panic).

use std::io::Cursor;

use tl_format::{ChunkKind, Codec, Error, Event, Header, PageInfo, Reader, Writer};

/// Deterministic pseudo-random generator (xorshift64), so tests need no dependencies.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn header() -> Header {
    Header {
        qpc_frequency: 10_000_000,
        start_qpc: 1_000,
        start_unix_ms: 0,
        pages: vec![
            PageInfo {
                id: 0,
                name: "physics".into(),
                size: 64,
            },
            PageInfo {
                id: 1,
                name: "graphics".into(),
                size: 24,
            },
        ],
        meta: vec![("game".into(), "acr".into())],
    }
}

/// A small complete recording with frames (compressed and raw), events and an End chunk.
fn sample() -> Vec<u8> {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let mut w = Writer::new(Cursor::new(Vec::new()), &header(), 1).unwrap();
    let ts: Vec<i64> = (0..20).map(|i| 1_000 + i * 30_000).collect();
    let smooth: Vec<u8> = (0..20 * 64).map(|i| (i / 64) as u8).collect();
    let noise: Vec<u8> = (0..20 * 24).map(|_| rng.next() as u8).collect();
    w.write_frames(0, &ts, &smooth).unwrap();
    w.write_frames(1, &ts, &noise).unwrap();
    w.write_events(&[Event {
        ts: 5,
        kind: 1,
        data: b"x".to_vec(),
    }])
    .unwrap();
    w.finish(&[("k".into(), "v".into())]).unwrap().into_inner()
}

/// Read everything a viewer would read; errors are fine, panics are not.
fn read_all(bytes: &[u8]) {
    let Ok(mut r) = Reader::new(Cursor::new(bytes)) else {
        return;
    };
    let Ok(scan) = r.scan() else { return };
    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames => {
                if let Ok(f) = r.read_frames(c) {
                    for (ts, frame) in f.iter() {
                        let _ = r.header().seconds(ts);
                        assert_eq!(frame.len(), f.page_size);
                    }
                }
            }
            ChunkKind::Events => {
                let _ = r.read_events(c);
            }
            ChunkKind::End => {
                let _ = r.read_end_stats(c);
            }
        }
    }
}

#[test]
fn sample_is_readable() {
    let bytes = sample();
    let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
    let scan = r.scan().unwrap();
    assert!(scan.complete);
    assert_eq!(scan.chunks.len(), 4);
}

#[test]
fn random_corruption_never_panics() {
    let good = sample();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + rng.below(4) {
            let i = rng.below(bytes.len());
            bytes[i] = rng.next() as u8;
        }
        if rng.below(4) == 0 {
            bytes.truncate(rng.below(bytes.len()));
        }
        read_all(&bytes);
    }
}

/// Header fields are CRC-protected; fix the CRC so corrupt values reach the parser.
fn with_header_edit(edit: impl Fn(&mut [u8])) -> Vec<u8> {
    let mut bytes = sample();
    let body_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    edit(&mut bytes[10..10 + body_len]);
    let crc = crc32fast::hash(&bytes[10..10 + body_len]);
    bytes[10 + body_len..14 + body_len].copy_from_slice(&crc.to_le_bytes());
    bytes
}

/// Offset (in the header body) of the first page's size: qpc, start, unix ms, count, id.
const FIRST_PAGE_SIZE: usize = 8 + 8 + 8 + 2 + 2;

#[test]
fn absurd_page_sizes_are_rejected() {
    for size in [0u32, 1, 63, 65, u32::MAX - 7, u32::MAX] {
        let bytes = with_header_edit(|body| {
            body[FIRST_PAGE_SIZE..FIRST_PAGE_SIZE + 4].copy_from_slice(&size.to_le_bytes());
        });
        let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
        let scan = r.scan().unwrap();
        assert!(r.read_frames(&scan.chunks[0]).is_err(), "page size {size}");
        read_all(&bytes);
    }
}

#[test]
fn absurd_chunk_counts_are_rejected() {
    let good = sample();
    let first = Reader::new(Cursor::new(&good))
        .unwrap()
        .scan()
        .unwrap()
        .chunks[0];
    // `count` sits 8 bytes into the chunk header and is not covered by the payload CRC.
    let at = first.offset as usize - tl_format::CHUNK_HEADER_LEN + 8;
    for count in [0u32, 1, 19, 21, u32::MAX / 72, u32::MAX] {
        let mut bytes = good.clone();
        bytes[at..at + 4].copy_from_slice(&count.to_le_bytes());
        let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
        let scan = r.scan().unwrap();
        assert!(r.read_frames(&scan.chunks[0]).is_err(), "count {count}");
    }
}

#[test]
fn extreme_timestamps_do_not_overflow() {
    let h = Header {
        start_qpc: i64::MAX,
        ..header()
    };
    assert!(h.seconds(i64::MIN).is_finite());
}

#[test]
fn header_errors() {
    let good = sample();

    let mut bad_version = good.clone();
    bad_version[4..6].copy_from_slice(&99u16.to_le_bytes());
    assert!(matches!(
        Reader::new(Cursor::new(&bad_version)),
        Err(Error::UnsupportedVersion(99))
    ));

    let mut too_large = good.clone();
    too_large[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Reader::new(Cursor::new(&too_large)).is_err());

    let mut bad_crc = good.clone();
    bad_crc[12] ^= 0xFF;
    assert!(Reader::new(Cursor::new(&bad_crc)).is_err());

    let zero_freq = with_header_edit(|body| body[..8].fill(0));
    assert!(Reader::new(Cursor::new(&zero_freq)).is_err());

    // A frames chunk referring to a page the header does not declare.
    let unknown_page = with_header_edit(|body| body[FIRST_PAGE_SIZE - 2] = 7);
    let mut r = Reader::new(Cursor::new(&unknown_page)).unwrap();
    let scan = r.scan().unwrap();
    assert!(r.read_frames(&scan.chunks[0]).is_err());

    for len in 0..14 {
        assert!(Reader::new(Cursor::new(&good[..len])).is_err());
    }
}

#[test]
fn zstd_chunk_with_a_wrong_raw_len_is_rejected() {
    let zstd_chunk = |bytes: &[u8]| {
        let mut r = Reader::new(Cursor::new(bytes)).unwrap();
        r.scan()
            .unwrap()
            .chunks
            .into_iter()
            .find(|c| c.header.codec == Codec::Zstd)
    };
    let mut bytes = sample();
    let chunk = zstd_chunk(&bytes).expect("the sample has a zstd chunk");
    // `raw_len` sits at byte 28 of the 40-byte chunk header.
    let at = chunk.offset as usize - 40 + 28;
    bytes[at..at + 4].copy_from_slice(&(200u32 << 20).to_le_bytes());
    let chunk = zstd_chunk(&bytes).unwrap();
    assert_eq!(chunk.header.raw_len, 200 << 20);
    let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
    assert!(r.read_payload(&chunk).is_err());
}
