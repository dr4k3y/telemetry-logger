//! Sampler thread: polls the game, decides when to record and copies pages
//! into blocks. The recording path performs no allocation, no I/O and never
//! blocks on the writer: every send to the writer is a `try_send`.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tl_format::{Event, PageInfo};
use tl_win::time::duration_to_qpc;
use tl_win::{HiResTimer, qpc_frequency, qpc_now};

use crate::block::FrameBlock;
use crate::events;
use crate::session::{Decision, SessionTracker, StopReason, TrackerConfig};
use crate::source::{GameSource, PageDesc, Phase, Polling};
use crate::status::{CaptureState, SharedStatus};
use crate::writer::{Msg, SessionEnd, SessionStart};

pub(crate) struct SamplerConfig {
    pub polling: Polling,
    pub idle_poll_period: Duration,
    pub attach_interval: Duration,
    pub flush_interval: Duration,
    pub tracker: TrackerConfig,
    pub app_version: String,
    pub record_rates: Vec<(&'static str, u32)>,
}

pub(crate) struct Shared {
    pub stop: Arc<AtomicBool>,
    pub auto_record: Arc<AtomicBool>,
    pub status: SharedStatus,
}

pub(crate) struct Sampler<S: GameSource> {
    source: S,
    cfg: SamplerConfig,
    shared: Shared,
    out: Outbox,
    pool: Pool,
    timer: HiResTimer,
    tracker: SessionTracker,
    /// Per page: block being filled.
    open: Vec<Option<FrameBlock>>,
    /// Per page: QPC when the next read is due, and ticks between reads.
    next_read: Vec<i64>,
    min_ticks: Vec<i64>,
    flush_ticks: i64,
    last_phase: Option<Phase>,
    stats: RecStats,
    /// QPC ticks per second.
    freq: i64,
    /// QPC when the game was last checked for being alive.
    last_alive_check: i64,
    /// QPC when the dropped-frames status was last published.
    last_status: i64,
    /// Physics counter seen on the previous poll.
    last_counter: Option<i64>,
    /// Dropped events last reported in the status.
    reported_dropped_events: u64,
}

#[derive(Default)]
struct RecStats {
    started: i64,
    frames: Vec<u64>,
    dropped: u64,
}

impl<S: GameSource> Sampler<S> {
    pub fn new(
        source: S,
        cfg: SamplerConfig,
        shared: Shared,
        tx: SyncSender<Msg>,
        pool: Pool,
        timer: HiResTimer,
    ) -> Self {
        let pages = source.pages();
        Self {
            tracker: SessionTracker::new(cfg.tracker),
            open: pages.iter().map(|_| None).collect(),
            next_read: vec![0; pages.len()],
            min_ticks: pages
                .iter()
                .map(|p| min_interval(p, &cfg.record_rates))
                .collect(),
            flush_ticks: duration_to_qpc(cfg.flush_interval),
            last_phase: None,
            stats: RecStats {
                frames: vec![0; pages.len()],
                ..RecStats::default()
            },
            freq: qpc_frequency(),
            last_alive_check: 0,
            last_status: 0,
            last_counter: None,
            reported_dropped_events: 0,
            source,
            cfg,
            shared,
            out: Outbox::new(tx),
            pool,
            timer,
        }
    }

    pub fn run(mut self) {
        while !self.shared.stop.load(Ordering::Relaxed) {
            // Messages left over while the writer was behind, e.g. the End
            // of a recording, also go out while nothing is recorded.
            self.out.send_pending();
            self.report_dropped_events();
            if !self.try_attach() {
                continue;
            }

            let now = qpc_now();
            let (decision, phase, new_step) = self.decide(now);

            // Poll fast only while actually driving; paused or idle recordings
            // only need to notice when driving resumes.
            let fast = matches!(
                decision,
                Decision::Start | Decision::Split | Decision::Continue { live: true }
            );
            self.apply(decision, now);
            self.report(now, phase);
            self.wait(fast, new_step);
        }

        if self.tracker.stop_if_recording(StopReason::Shutdown) != Decision::Idle {
            self.end(qpc_now(), StopReason::Shutdown);
        }
        // Nothing is sampled any more, so waiting for the writer is fine
        // here; the recording must be finished on disk.
        self.out.send_pending_blocking();
        self.source.detach();
        self.shared
            .status
            .update(|s| s.state = CaptureState::Stopped);
    }

    /// Returns `false` when the game is not attached yet; the caller then
    /// starts the next loop iteration.
    fn try_attach(&mut self) -> bool {
        if self.source.is_attached() {
            return true;
        }
        match self.source.attach() {
            Ok(true) => {
                let game = self.source.game_id();
                self.shared.status.update(|s| {
                    s.state = CaptureState::Attached;
                    s.game = Some(game);
                });
                self.last_alive_check = qpc_now();
                true
            }
            Ok(false) => {
                self.free_blocks();
                std::thread::park_timeout(self.cfg.attach_interval);
                false
            }
            Err(e) => {
                self.shared
                    .status
                    .update_quiet(|s| s.error = Some(format!("cannot attach: {e}")));
                self.free_blocks();
                std::thread::park_timeout(self.cfg.attach_interval);
                false
            }
        }
    }

    /// While the game is detached, free the blocks (also those the writer
    /// returned since the last call). Never during a recording: its open
    /// blocks may still hold frames.
    fn free_blocks(&mut self) {
        if !self.tracker.is_recording() {
            self.pool.free(&mut self.open);
        }
    }

    /// Put the number of dropped events in the status (and so in the log)
    /// when it changes.
    fn report_dropped_events(&mut self) {
        let n = self.out.dropped_events;
        if n != self.reported_dropped_events {
            self.reported_dropped_events = n;
            self.shared.status.update(|s| {
                s.warning = Some(format!("{n} events dropped: the writer is behind"));
            });
        }
    }

    /// Poll the game (and the alive check, once per second) and ask the
    /// tracker what to do. Returns the decision, the observed phase (if the
    /// game was observed) and whether the physics counter advanced.
    fn decide(&mut self, now: i64) -> (Decision, Option<Phase>, bool) {
        let alive = if now - self.last_alive_check >= self.freq {
            self.last_alive_check = now;
            self.source.alive()
        } else {
            true
        };

        let mut phase = None;
        let mut new_step = false;
        let decision = if alive {
            let obs = self.source.observe(now);
            phase = Some(obs.phase);
            new_step = self.last_counter.replace(obs.physics_counter) != Some(obs.physics_counter);
            if self.shared.auto_record.load(Ordering::Relaxed) {
                self.tracker.update(now, Some(obs))
            } else {
                self.tracker.stop_if_recording(StopReason::Disabled)
            }
        } else {
            self.source.detach();
            self.shared
                .status
                .update(|s| s.state = CaptureState::Waiting);
            self.tracker.update(now, None)
        };
        (decision, phase, new_step)
    }

    fn apply(&mut self, decision: Decision, now: i64) {
        match decision {
            Decision::Idle => {}
            Decision::Start => {
                self.begin(now);
                self.sample(now, true);
            }
            Decision::Continue { live } => self.sample(now, live),
            Decision::Split => {
                self.end(now, StopReason::SessionChanged);
                self.begin(now);
                self.sample(now, true);
            }
            Decision::Stop(reason) => self.end(now, reason),
        }
    }

    /// Phase event on change, and the dropped-frames status once per second,
    /// both only while recording.
    fn report(&mut self, now: i64, phase: Option<Phase>) {
        if !self.tracker.is_recording() {
            return;
        }
        if let Some(p) = phase
            && self.last_phase != Some(p)
        {
            self.send_event(now, events::PHASE, events::phase_data(p));
            self.last_phase = Some(p);
            self.shared.status.update(|s| s.phase = Some(p));
        }
        if now - self.last_status >= self.freq {
            self.last_status = now;
            let dropped = self.stats.dropped;
            self.shared
                .status
                .update_quiet(|s| s.dropped_frames = dropped);
        }
    }

    fn wait(&mut self, fast: bool, new_step: bool) {
        if fast {
            // How to wait for the next step is up to the game.
            self.source
                .wait_live(&self.timer, &self.cfg.polling, new_step);
        } else if self.source.is_attached() {
            std::thread::park_timeout(self.cfg.idle_poll_period);
        }
    }

    fn begin(&mut self, now: i64) {
        // Make the blocks on the first recording after attaching.
        self.pool.fill();
        self.source.reset_change_tracking();
        self.next_read.fill(i64::MIN / 2);
        self.last_phase = None;
        self.stats = RecStats {
            started: now,
            frames: vec![0; self.open.len()],
            dropped: 0,
        };

        let mut meta = self.source.session_meta();
        meta.push((
            tl_format::meta::APP_VERSION.into(),
            self.cfg.app_version.clone(),
        ));
        for (page, hz) in &self.cfg.record_rates {
            meta.push((tl_format::meta::record_rate(page), hz.to_string()));
        }
        let start = SessionStart {
            game: self.source.game_id(),
            pages: self
                .source
                .pages()
                .iter()
                .map(|p| PageInfo {
                    id: p.id,
                    name: p.name.into(),
                    size: p.size as u32,
                })
                .collect(),
            meta,
            qpc_frequency: qpc_frequency() as u64,
            start_qpc: now,
            start_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
        };
        self.out.control(Msg::Begin(Box::new(start)));
        self.send_event(now, events::RECORDING_START, Vec::new());
        self.shared.status.update(|s| {
            s.state = CaptureState::Recording;
            s.frames_written = 0;
            s.bytes_written = 0;
            s.dropped_frames = 0;
        });
    }

    fn end(&mut self, now: i64, reason: StopReason) {
        for slot in &mut self.open {
            self.out.flush(slot, &mut self.stats.dropped);
        }
        self.send_event(
            now,
            events::RECORDING_STOP,
            reason.as_str().as_bytes().to_vec(),
        );

        let secs = (now - self.stats.started) as f64 / qpc_frequency() as f64;
        let mut stats: Vec<(String, String)> = self
            .source
            .pages()
            .iter()
            .zip(&self.stats.frames)
            .map(|(p, n)| (format!("frames.{}", p.name), n.to_string()))
            .collect();
        stats.push(("dropped_frames".into(), self.stats.dropped.to_string()));
        stats.push(("duration_s".into(), format!("{secs:.3}")));
        self.out
            .control(Msg::End(Box::new(SessionEnd { reason, stats })));

        let attached = self.source.is_attached();
        let dropped = self.stats.dropped;
        self.shared.status.update(|s| {
            s.state = if attached {
                CaptureState::Attached
            } else {
                CaptureState::Waiting
            };
            s.dropped_frames = dropped;
            s.phase = None;
        });
    }

    /// Hot path: copy changed pages into their blocks.
    fn sample(&mut self, now: i64, live: bool) {
        let pages = self.source.pages();
        for (i, page) in pages.iter().enumerate() {
            if page.live_only && !live {
                continue;
            }
            if now < self.next_read[i] {
                continue;
            }
            // Reads are due on a fixed grid, so a page limited to N reads per
            // second gets N on average even though every read waits for the
            // next poll; after a pause the grid restarts.
            let next = self.next_read[i] + self.min_ticks[i];
            self.next_read[i] = if next > now {
                next
            } else {
                now + self.min_ticks[i]
            };

            if self.open[i].as_ref().is_some_and(|b| !b.has_room()) {
                self.out.flush(&mut self.open[i], &mut self.stats.dropped);
            }
            let block = match &mut self.open[i] {
                Some(b) => b,
                slot @ None => match self.pool.take() {
                    Some(mut b) => {
                        b.reset(page.id, page.size);
                        slot.insert(b)
                    }
                    // Writer is behind and all blocks are in flight: skip, never wait.
                    None => {
                        self.stats.dropped += 1;
                        continue;
                    }
                },
            };
            let source = &mut self.source;
            if block.push_with(now, |buf| source.read_if_changed(page.id, buf)) {
                self.stats.frames[i] += 1;
            }
        }

        for slot in &mut self.open {
            if slot
                .as_ref()
                .and_then(FrameBlock::first_ts)
                .is_some_and(|t| now - t >= self.flush_ticks)
            {
                self.out.flush(slot, &mut self.stats.dropped);
            }
        }
    }

    fn send_event(&mut self, ts: i64, kind: u16, data: Vec<u8>) {
        self.out.event(Event { ts, kind, data });
    }
}

/// QPC ticks between reads of a page: its own minimum interval, or the
/// interval of its recording rate if that is slower.
fn min_interval(page: &PageDesc, rates: &[(&str, u32)]) -> i64 {
    let rate = rates.iter().find(|(name, _)| *name == page.name);
    match rate {
        Some(&(_, hz)) if hz > 0 => {
            duration_to_qpc(page.min_interval.max(Duration::from_secs(1) / hz))
        }
        _ => duration_to_qpc(page.min_interval),
    }
}

/// Most messages kept while the writer queue is full. Events beyond this
/// are dropped (and counted).
const PENDING_LEN: usize = 32;
/// Room kept on top of [`PENDING_LEN`] for Begin and End, which are never
/// dropped, so keeping them does not allocate either.
const PENDING_CONTROL: usize = 4;

/// The sampler's end of the writer queue. Nothing here waits for the
/// writer: a message that does not fit is kept in a small queue (allocated
/// once) and sent first, in order, at the next flush or loop pass.
pub(crate) struct Outbox {
    tx: SyncSender<Msg>,
    pending: VecDeque<Msg>,
    /// Events dropped because the pending queue was full.
    pub dropped_events: u64,
}

impl Outbox {
    pub fn new(tx: SyncSender<Msg>) -> Self {
        Self {
            tx,
            pending: VecDeque::with_capacity(PENDING_LEN + PENDING_CONTROL),
            dropped_events: 0,
        }
    }

    /// Send the pending messages, oldest first, while the writer queue has
    /// room. Returns whether none is left.
    pub fn send_pending(&mut self) -> bool {
        while let Some(msg) = self.pending.pop_front() {
            match self.tx.try_send(msg) {
                Ok(()) => {}
                Err(TrySendError::Full(msg)) => {
                    self.pending.push_front(msg);
                    return false;
                }
                // The writer is gone: nothing can be delivered any more.
                Err(TrySendError::Disconnected(_)) => self.pending.clear(),
            }
        }
        true
    }

    /// Send the pending messages, waiting for room. Only for shutdown.
    pub fn send_pending_blocking(&mut self) {
        while let Some(msg) = self.pending.pop_front() {
            if self.tx.send(msg).is_err() {
                self.pending.clear();
            }
        }
    }

    /// Send an event, or keep it for later; drop it when too many wait.
    pub fn event(&mut self, event: Event) {
        let msg = Msg::Event(event);
        if self.send_pending() {
            self.send_or_keep(msg);
        } else if self.pending.len() < PENDING_LEN {
            self.pending.push_back(msg);
        } else {
            self.dropped_events += 1;
        }
    }

    /// Send Begin or End, or keep it for later. These are never dropped:
    /// without them a recording would not be opened or finished.
    pub fn control(&mut self, msg: Msg) {
        if self.send_pending() {
            self.send_or_keep(msg);
        } else {
            self.pending.push_back(msg);
        }
    }

    fn send_or_keep(&mut self, msg: Msg) {
        if let Err(TrySendError::Full(msg)) = self.tx.try_send(msg) {
            self.pending.push_back(msg);
        }
    }

    /// Hand a non-empty block to the writer. If the writer queue is full,
    /// or messages sent before still wait (they go first), the block's
    /// frames are dropped (counted) and the block is kept for reuse.
    pub fn flush(&mut self, slot: &mut Option<FrameBlock>, dropped: &mut u64) {
        let Some(block) = slot.take_if(|b| !b.is_empty()) else {
            return;
        };
        let msg = Msg::Frames(block);
        let sent = if self.send_pending() {
            self.tx.try_send(msg)
        } else {
            Err(TrySendError::Full(msg))
        };
        match sent {
            Ok(()) => {}
            Err(TrySendError::Full(Msg::Frames(mut block))) => {
                *dropped += block.len() as u64;
                let (page, size) = (block.page, block.page_size);
                block.reset(page, size);
                *slot = Some(block);
            }
            Err(_) => {}
        }
    }
}

/// The empty blocks the sampler fills. They are made when a recording
/// begins and freed while the game is detached, so a pipeline waiting for
/// its game holds no block memory.
pub(crate) struct Pool {
    rx: Receiver<FrameBlock>,
    tx: SyncSender<FrameBlock>,
    size: usize,
    /// Blocks that exist: in the pool, being filled or with the writer.
    alive: usize,
}

impl Pool {
    /// An empty pool for `size` blocks, and the sender the writer returns
    /// blocks with.
    pub fn new(size: usize) -> (Self, SyncSender<FrameBlock>) {
        let (tx, rx) = sync_channel(size);
        let pool = Self {
            rx,
            tx: tx.clone(),
            size,
            alive: 0,
        };
        (pool, tx)
    }

    /// Make the missing blocks. This allocates, so it is never called per
    /// sample.
    pub fn fill(&mut self) {
        while self.alive < self.size {
            // The channel holds `size` blocks and at most `size` exist, so
            // this always has room.
            if self.tx.try_send(FrameBlock::new()).is_err() {
                break;
            }
            self.alive += 1;
        }
    }

    /// An empty block, if one is back from the writer.
    pub fn take(&mut self) -> Option<FrameBlock> {
        self.rx.try_recv().ok()
    }

    /// Free the blocks in `open` and in the pool. Blocks still with the
    /// writer come back later and are freed by the next call (or reused).
    pub fn free(&mut self, open: &mut [Option<FrameBlock>]) {
        for slot in open {
            if slot.take().is_some() {
                self.alive = self.alive.saturating_sub(1);
            }
        }
        while self.rx.try_recv().is_ok() {
            self.alive = self.alive.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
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
}
