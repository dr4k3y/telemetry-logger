use super::*;

fn block_with(frames: usize) -> FrameBlock {
    let mut b = FrameBlock::new();
    b.reset(3, 8);
    for i in 0..frames {
        b.push_with(i as i64, |_| true);
    }
    b
}

fn event(ts: i64) -> Event {
    Event {
        ts,
        kind: events::PHASE,
        data: Vec::new(),
    }
}

fn end() -> Msg {
    Msg::End(Box::new(SessionEnd {
        reason: StopReason::Shutdown,
        stats: Vec::new(),
    }))
}

/// A short name for each message, to check the order.
fn kind(msg: &Msg) -> String {
    match msg {
        Msg::Begin(_) => "begin".into(),
        Msg::Frames(b) => format!("frames {}", b.len()),
        Msg::Event(e) => format!("event {}", e.ts),
        Msg::End(_) => "end".into(),
        Msg::SetOutput(_) => "output".into(),
        Msg::Shutdown => "shutdown".into(),
    }
}

fn received(rx: &Receiver<Msg>) -> Vec<String> {
    rx.try_iter().map(|m| kind(&m)).collect()
}

#[test]
fn flush_hands_full_blocks_to_the_writer() {
    let (tx, rx) = sync_channel(1);
    let mut out = Outbox::new(tx);
    let mut slot = Some(block_with(5));
    let mut dropped = 0;
    out.flush(&mut slot, &mut dropped);
    assert!(slot.is_none());
    assert_eq!(dropped, 0);
    assert!(matches!(rx.try_recv(), Ok(Msg::Frames(b)) if b.len() == 5));
}

#[test]
fn flush_with_a_full_queue_drops_frames_and_keeps_the_block() {
    let (tx, _rx) = sync_channel(1);
    tx.send(Msg::Shutdown).unwrap();
    let mut out = Outbox::new(tx);
    let mut slot = Some(block_with(5));
    let mut dropped = 0;
    out.flush(&mut slot, &mut dropped);
    assert_eq!(dropped, 5);
    let b = slot.expect("block kept for reuse");
    assert!(b.is_empty());
    assert_eq!((b.page, b.page_size), (3, 8));
}

#[test]
fn an_event_on_a_full_queue_does_not_block_and_is_sent_at_the_next_flush() {
    let (tx, rx) = sync_channel(1);
    tx.send(Msg::Shutdown).unwrap();
    let mut out = Outbox::new(tx);
    out.event(event(1));
    out.control(end());
    assert_eq!(out.pending.len(), 2);
    assert_eq!(received(&rx), ["shutdown"]);

    // Room for one: the oldest pending message goes first, and frames
    // never overtake what waits.
    let mut slot = Some(block_with(2));
    let mut dropped = 0;
    out.flush(&mut slot, &mut dropped);
    assert_eq!(dropped, 2);
    assert_eq!(received(&rx), ["event 1"]);
    // The sampler loop also sends what waits, while nothing is recorded.
    assert!(out.send_pending());
    assert_eq!(received(&rx), ["end"]);
    assert!(out.pending.is_empty());

    slot = Some(block_with(3));
    out.flush(&mut slot, &mut dropped);
    assert_eq!(received(&rx), ["frames 3"]);
    assert_eq!(out.dropped_events, 0);
}

#[test]
fn events_beyond_the_pending_queue_are_dropped_and_counted() {
    let (tx, rx) = sync_channel(1);
    tx.send(Msg::Shutdown).unwrap();
    let mut out = Outbox::new(tx);
    let capacity = out.pending.capacity();
    for ts in 0..PENDING_LEN as i64 + 5 {
        out.event(event(ts));
    }
    assert_eq!(out.pending.len(), PENDING_LEN);
    assert_eq!(out.dropped_events, 5);
    // Begin and End are kept even then, without allocating.
    out.control(end());
    assert_eq!(out.pending.len(), PENDING_LEN + 1);
    assert_eq!(out.pending.capacity(), capacity);

    // Everything kept arrives in order.
    let reader = std::thread::spawn(move || rx.iter().map(|m| kind(&m)).collect::<Vec<_>>());
    out.send_pending_blocking();
    drop(out);
    let got = reader.join().unwrap();
    let mut want = vec!["shutdown".to_string()];
    want.extend((0..PENDING_LEN).map(|ts| format!("event {ts}")));
    want.push("end".into());
    assert_eq!(got, want);
}

#[test]
fn a_gone_writer_does_not_block() {
    let (tx, rx) = sync_channel(1);
    drop(rx);
    let mut out = Outbox::new(tx);
    out.event(event(1));
    out.control(end());
    out.flush(&mut Some(block_with(1)), &mut 0);
    out.send_pending_blocking();
    assert!(out.pending.is_empty());
    assert_eq!(out.dropped_events, 0);
}

#[test]
fn the_pool_is_made_on_fill_and_freed_on_free() {
    let (mut pool, writer) = Pool::new(3);
    assert!(
        pool.take().is_none(),
        "no blocks before the first recording"
    );
    pool.fill();
    assert_eq!(pool.alive, 3);

    // One block being filled, one with the writer, one in the pool.
    let mut open = [pool.take(), None];
    let with_writer = pool.take().unwrap();
    pool.fill();
    assert_eq!(pool.alive, 3, "fill makes only missing blocks");

    pool.free(&mut open);
    assert!(open.iter().all(Option::is_none));
    assert_eq!(pool.alive, 1, "the block with the writer still exists");

    // It comes back later and is freed by the next call.
    writer.try_send(with_writer).unwrap();
    pool.free(&mut open);
    assert_eq!(pool.alive, 0);
    assert!(pool.take().is_none());

    pool.fill();
    assert_eq!(pool.alive, 3);
}

fn page(min_interval: Duration) -> PageDesc {
    PageDesc {
        id: 0,
        name: "p",
        size: 8,
        min_interval,
        live_only: false,
    }
}

#[test]
fn min_interval_without_a_rate_is_the_page_interval() {
    let p = page(Duration::from_millis(10));
    assert_eq!(
        min_interval(&p, &[]),
        duration_to_qpc(Duration::from_millis(10))
    );
    let other = [("other", 1000)];
    assert_eq!(
        min_interval(&p, &other),
        duration_to_qpc(Duration::from_millis(10))
    );
}

#[test]
fn min_interval_with_rate_zero_is_the_page_interval() {
    let p = page(Duration::from_millis(10));
    let rates = [("p", 0)];
    assert_eq!(
        min_interval(&p, &rates),
        duration_to_qpc(Duration::from_millis(10))
    );
}

#[test]
fn min_interval_with_a_slower_rate_is_one_over_the_rate() {
    let p = page(Duration::from_millis(10));
    let rates = [("p", 10)];
    assert_eq!(
        min_interval(&p, &rates),
        duration_to_qpc(Duration::from_millis(100))
    );
}

#[test]
fn min_interval_with_a_faster_rate_is_the_page_interval() {
    let p = page(Duration::from_millis(10));
    let rates = [("p", 1000)];
    assert_eq!(
        min_interval(&p, &rates),
        duration_to_qpc(Duration::from_millis(10))
    );
}

#[test]
fn empty_blocks_are_not_sent() {
    let (tx, rx) = sync_channel(1);
    let mut slot = Some(block_with(0));
    Outbox::new(tx).flush(&mut slot, &mut 0);
    assert!(slot.is_some());
    assert!(rx.try_recv().is_err());
}
