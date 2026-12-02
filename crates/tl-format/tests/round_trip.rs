use std::io::Cursor;

use tl_format::{ChunkKind, Codec, Event, Header, PageInfo, Reader, Writer, meta};

const PHYS: u16 = 0;
const GFX: u16 = 1;
const PHYS_SIZE: usize = 800;
const GFX_SIZE: usize = 1588;

/// Deterministic pseudo-random generator (xorshift64), so tests need no dependencies.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn header() -> Header {
    Header {
        qpc_frequency: 10_000_000,
        start_qpc: 1_000,
        start_unix_ms: 1_764_700_000_000,
        pages: vec![
            PageInfo {
                id: PHYS,
                name: "physics".into(),
                size: PHYS_SIZE as u32,
            },
            PageInfo {
                id: GFX,
                name: "graphics".into(),
                size: GFX_SIZE as u32,
            },
        ],
        meta: vec![
            (meta::GAME.into(), "acr".into()),
            (meta::CAR.into(), "Lancia Stratos HF".into()),
        ],
    }
}

/// Telemetry-like frames: a packet counter plus slowly changing floats.
fn frames(n: usize, size: usize, start_id: u32) -> (Vec<i64>, Vec<u8>) {
    let mut ts = Vec::with_capacity(n);
    let mut data = Vec::with_capacity(n * size);
    for i in 0..n {
        ts.push(1_000 + i as i64 * 30_030);
        data.extend_from_slice(&(start_id + i as u32).to_le_bytes());
        for k in 1..size / 4 {
            let v = ((i as f32) * 0.01 + k as f32).sin();
            data.extend_from_slice(&v.to_le_bytes());
        }
    }
    (ts, data)
}

struct Written {
    bytes: Vec<u8>,
    phys: Vec<(Vec<i64>, Vec<u8>)>,
    gfx: (Vec<i64>, Vec<u8>),
    events: Vec<Event>,
}

fn write_sample(finish: bool) -> Written {
    let mut w = Writer::new(Cursor::new(Vec::new()), &header(), 1).unwrap();
    let phys: Vec<_> = (0..3).map(|c| frames(333, PHYS_SIZE, c * 333)).collect();
    let gfx = frames(60, GFX_SIZE, 0);
    let events = vec![
        Event {
            ts: 1_000,
            kind: 1,
            data: vec![2],
        },
        Event {
            ts: 5_000,
            kind: 7,
            data: b"stage restart".to_vec(),
        },
    ];
    w.write_frames(PHYS, &phys[0].0, &phys[0].1).unwrap();
    w.write_frames(GFX, &gfx.0, &gfx.1).unwrap();
    w.write_events(&events).unwrap();
    w.write_frames(PHYS, &phys[1].0, &phys[1].1).unwrap();
    w.write_frames(PHYS, &phys[2].0, &phys[2].1).unwrap();
    let bytes = if finish {
        w.finish(&[("frames.physics".into(), "999".into())])
            .unwrap()
            .into_inner()
    } else {
        w.flush().unwrap();
        w.get_ref().get_ref().clone()
    };
    Written {
        bytes,
        phys,
        gfx,
        events,
    }
}

#[test]
fn round_trip() {
    let s = write_sample(true);
    let mut r = Reader::new(Cursor::new(&s.bytes)).unwrap();
    assert_eq!(r.header(), &header());
    assert_eq!(r.header().meta(meta::CAR), Some("Lancia Stratos HF"));

    let scan = r.scan().unwrap();
    assert!(scan.complete);
    assert!(scan.damaged_tail.is_none());
    let kinds: Vec<_> = scan.chunks.iter().map(|c| c.header.kind).collect();
    use ChunkKind::*;
    assert_eq!(kinds, [Frames, Frames, Events, Frames, Frames, End]);

    let f = r.read_frames(&scan.chunks[0]).unwrap();
    assert_eq!(
        (f.timestamps.as_slice(), f.data.as_slice()),
        (s.phys[0].0.as_slice(), s.phys[0].1.as_slice())
    );
    assert_eq!(f.frame(1), &s.phys[0].1[PHYS_SIZE..2 * PHYS_SIZE]);

    let g = r.read_frames(&scan.chunks[1]).unwrap();
    assert_eq!(g.page, GFX);
    assert_eq!((g.timestamps, g.data), s.gfx.clone());

    assert_eq!(r.read_events(&scan.chunks[2]).unwrap(), s.events);
    for (chunk, expected) in scan.chunks[3..5].iter().zip(&s.phys[1..]) {
        let f = r.read_frames(chunk).unwrap();
        assert_eq!((&f.timestamps, &f.data), (&expected.0, &expected.1));
    }
    assert_eq!(
        r.read_end_stats(&scan.chunks[5]).unwrap(),
        vec![("frames.physics".to_string(), "999".to_string())]
    );
}

#[test]
fn telemetry_like_frames_compress() {
    let s = write_sample(true);
    let mut r = Reader::new(Cursor::new(&s.bytes)).unwrap();
    let scan = r.scan().unwrap();
    let h = scan.chunks[0].header;
    assert_eq!(h.codec, Codec::Zstd);
    assert!(
        h.stored_len * 2 < h.raw_len,
        "stored {} vs raw {}",
        h.stored_len,
        h.raw_len
    );
}

#[test]
fn incompressible_payload_is_stored_raw() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let data: Vec<u8> = (0..PHYS_SIZE * 4).map(|_| rng.next() as u8).collect();
    let ts = [1, 2, 3, 4];
    let mut w = Writer::new(Cursor::new(Vec::new()), &header(), 1).unwrap();
    w.write_frames(PHYS, &ts, &data).unwrap();
    let bytes = w.finish(&[]).unwrap().into_inner();

    let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
    let scan = r.scan().unwrap();
    assert_eq!(scan.chunks[0].header.codec, Codec::None);
    assert_eq!(r.read_frames(&scan.chunks[0]).unwrap().data, data);
}

/// A file cut at any point (crash, power loss) keeps every complete chunk.
#[test]
fn truncated_file_keeps_complete_chunks() {
    let full = write_sample(false).bytes;
    let mut r = Reader::new(Cursor::new(&full)).unwrap();
    let all = r.scan().unwrap();
    assert!(!all.complete, "no End chunk without finish()");
    assert!(all.damaged_tail.is_none());
    let header_len = all.chunks[0].offset as usize - tl_format::CHUNK_HEADER_LEN;

    // Every interesting cut point: around each chunk start, inside its header,
    // inside its payload and around its end.
    let mut cuts = vec![header_len, full.len() - 1];
    for c in &all.chunks {
        let start = c.offset as usize - tl_format::CHUNK_HEADER_LEN;
        let end = c.offset as usize + c.header.stored_len as usize;
        cuts.extend([start + 1, start + 20, start + 39, start + 40, start + 41]);
        cuts.extend([(start + end) / 2, end - 1, end, end + 1]);
    }
    cuts.retain(|&c| c >= header_len && c < full.len());

    for cut in cuts {
        let mut r = Reader::new(Cursor::new(&full[..cut])).unwrap();
        let scan = r.scan().unwrap();
        let expected = all
            .chunks
            .iter()
            .filter(|c| c.offset + u64::from(c.header.stored_len) <= cut as u64)
            .count();
        assert_eq!(scan.chunks.len(), expected, "cut at {cut}");
        assert!(!scan.complete);
        let at_boundary = cut == header_len
            || all
                .chunks
                .iter()
                .any(|c| c.offset as usize + c.header.stored_len as usize == cut);
        assert_eq!(scan.damaged_tail.is_none(), at_boundary, "cut at {cut}");
        for c in &scan.chunks {
            r.read_payload(c).unwrap();
        }
    }
}

#[test]
fn corrupted_payload_is_detected() {
    let mut bytes = write_sample(true).bytes;
    let scan = Reader::new(Cursor::new(&bytes)).unwrap().scan().unwrap();
    let target = scan.chunks[0].offset as usize + 10;
    bytes[target] ^= 0xFF;

    let mut r = Reader::new(Cursor::new(&bytes)).unwrap();
    let scan = r.scan().unwrap();
    assert!(r.read_frames(&scan.chunks[0]).is_err());
    assert!(
        r.read_frames(&scan.chunks[1]).is_ok(),
        "other chunks stay readable"
    );
}

#[test]
fn not_a_recording() {
    assert!(matches!(
        Reader::new(Cursor::new(
            b"hello world, definitely not a recording".to_vec()
        )),
        Err(tl_format::Error::BadMagic)
    ));
}
