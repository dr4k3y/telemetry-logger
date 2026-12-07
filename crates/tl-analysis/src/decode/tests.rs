use super::*;
use crate::channel::ValueKind;
use tl_format::{ChunkHeader, Codec};

#[test]
fn check_game_accepts_matching_game_and_layout() {
    let h = Header::test(&[], &[("game", "acr"), ("layout", "acr-1")]);
    assert!(check_game(&h, "acr", "acr-1").is_ok());
}

#[test]
fn check_game_reports_wrong_and_missing_values() {
    let h = Header::test(&[], &[("game", "lmu"), ("layout", "acr-1")]);
    let err = check_game(&h, "acr", "acr-1").unwrap_err();
    assert_eq!(
        err.to_string(),
        "unsupported recording (game lmu, layout acr-1)"
    );

    let h = Header::test(&[], &[("game", "acr")]);
    let err = check_game(&h, "acr", "acr-1").unwrap_err();
    assert_eq!(
        err.to_string(),
        "unsupported recording (game acr, layout ?)"
    );

    let h = Header::test(&[], &[]);
    let err = check_game(&h, "acr", "acr-1").unwrap_err();
    assert_eq!(err.to_string(), "unsupported recording (game ?, layout ?)");
}

#[test]
fn page_id_finds_page_of_expected_size() {
    let h = Header::test(&[(3, "physics", 12), (4, "graphics", 8)], &[]);
    assert_eq!(page_id(&h, "physics", 12).unwrap(), 3);
    assert_eq!(page_id(&h, "graphics", 8).unwrap(), 4);
}

#[test]
fn page_id_reports_missing_page() {
    let h = Header::test(&[(3, "physics", 12)], &[]);
    let err = page_id(&h, "graphics", 8).unwrap_err();
    assert_eq!(err.to_string(), "no graphics page in the recording");
}

#[test]
fn page_id_reports_wrong_size() {
    let h = Header::test(&[(3, "physics", 10)], &[]);
    let err = page_id(&h, "physics", 12).unwrap_err();
    assert_eq!(err.to_string(), "physics page has 10 bytes, expected 12");
}

#[test]
fn preloader_keeps_frame_times_values_and_chunks() {
    let channel = Channel {
        page: "p",
        group: "g",
        name: "v".into(),
        offset: 0,
        kind: ValueKind::U8,
        unit: "",
        scale: 1.0,
        add: 0.0,
    };
    let chunk = ChunkRef {
        offset: 0,
        header: ChunkHeader {
            kind: ChunkKind::Frames,
            codec: Codec::None,
            page: 7,
            count: 2,
            first_ts: 0,
            last_ts: 0,
            raw_len: 18,
            stored_len: 18,
            crc: 0,
        },
    };
    let frames = Frames {
        page: 7,
        page_size: 1,
        timestamps: vec![1000, 2000],
        data: vec![5, 9],
    };
    let h = Header {
        qpc_frequency: 1000,
        ..Header::test(&[], &[])
    };
    let channels = [channel];
    let mut p = Preloader::new(
        &channels,
        &["v".to_string(), "missing".to_string()],
        7,
        &[chunk],
    );
    p.add(&channels, &h, &chunk, &frames);
    let (frame_t, chunks, columns) = p.finish();
    assert_eq!(frame_t, vec![1.0, 2.0]);
    assert_eq!(chunks, vec![chunk]);
    assert_eq!(columns, vec![(0, vec![5.0, 9.0])]);
}

#[test]
fn scan_pages_reads_main_and_extra_pages_only() {
    use std::io::Cursor;
    use tl_format::Writer;

    let h = Header {
        qpc_frequency: 1000,
        ..Header::test(&[(1, "main", 1), (2, "extra", 1), (3, "other", 1)], &[])
    };
    let mut w = Writer::new(Vec::new(), &h, 1).unwrap();
    w.write_frames(1, &[1000, 2000], &[5, 9]).unwrap();
    w.write_frames(2, &[1500], &[7]).unwrap();
    w.write_frames(3, &[1600], &[8]).unwrap();
    w.write_events(&[Event {
        ts: 1700,
        kind: 4,
        data: vec![1],
    }])
    .unwrap();
    w.write_frames(1, &[3000], &[11]).unwrap();
    let bytes = w.finish(&[]).unwrap();

    let channels = [Channel {
        page: "main",
        group: "g",
        name: "v".into(),
        offset: 0,
        kind: ValueKind::U8,
        unit: "",
        scale: 1.0,
        add: 0.0,
    }];
    let mut r = Reader::new(Cursor::new(bytes)).unwrap();
    let mut seen = Vec::new();
    let scanned = scan_pages(
        &mut r,
        &channels,
        &["v".to_string()],
        1,
        &[2],
        |page, _, f| {
            seen.push((page, f.len()));
        },
    )
    .unwrap();

    // The page nobody asked for is never decoded.
    assert_eq!(seen, vec![(1, 2), (2, 1), (1, 1)]);
    assert_eq!(scanned.frame_t, vec![1.0, 2.0, 3.0]);
    assert_eq!(scanned.chunks.len(), 2);
    assert_eq!(scanned.preloaded, vec![(0, vec![5.0, 9.0, 11.0])]);
    assert_eq!(scanned.events.len(), 1);
    assert!(scanned.damaged_tail.is_none());
}
