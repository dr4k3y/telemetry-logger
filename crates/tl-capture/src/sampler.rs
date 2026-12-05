//! Sampler thread: polls the game, decides when to record and copies pages
//! into blocks. The recording path performs no allocation, no I/O and never
//! blocks on the writer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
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
    tx: SyncSender<Msg>,
    pool: Receiver<FrameBlock>,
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
        pool: Receiver<FrameBlock>,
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
            source,
            cfg,
            shared,
            tx,
            pool,
            timer,
        }
    }

    pub fn run(mut self) {
        while !self.shared.stop.load(Ordering::Relaxed) {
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
                std::thread::park_timeout(self.cfg.attach_interval);
                false
            }
            Err(e) => {
                self.shared
                    .status
                    .update_quiet(|s| s.error = Some(format!("cannot attach: {e}")));
                std::thread::park_timeout(self.cfg.attach_interval);
                false
            }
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
        let _ = self.tx.send(Msg::Begin(Box::new(start)));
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
            flush(slot, &self.tx, &mut self.stats.dropped);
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
        let _ = self
            .tx
            .send(Msg::End(Box::new(SessionEnd { reason, stats })));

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
                flush(&mut self.open[i], &self.tx, &mut self.stats.dropped);
            }
            let block = match &mut self.open[i] {
                Some(b) => b,
                slot @ None => match self.pool.try_recv() {
                    Ok(mut b) => {
                        b.reset(page.id, page.size);
                        slot.insert(b)
                    }
                    // Writer is behind and all blocks are in flight: skip, never wait.
                    Err(_) => {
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
                flush(slot, &self.tx, &mut self.stats.dropped);
            }
        }
    }

    fn send_event(&self, ts: i64, kind: u16, data: Vec<u8>) {
        let _ = self.tx.send(Msg::Event(Event { ts, kind, data }));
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

/// Hand a non-empty block to the writer. If the writer queue is full, the
/// block's frames are dropped (counted) and the block is kept for reuse.
fn flush(slot: &mut Option<FrameBlock>, tx: &SyncSender<Msg>, dropped: &mut u64) {
    let Some(block) = slot.take_if(|b| !b.is_empty()) else {
        return;
    };
    match tx.try_send(Msg::Frames(block)) {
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use super::*;

    fn block_with(frames: usize) -> FrameBlock {
        let mut b = FrameBlock::new();
        b.reset(3, 8);
        for i in 0..frames {
            b.push_with(i as i64, |_| true);
        }
        b
    }

    #[test]
    fn flush_hands_full_blocks_to_the_writer() {
        let (tx, rx) = sync_channel(1);
        let mut slot = Some(block_with(5));
        let mut dropped = 0;
        flush(&mut slot, &tx, &mut dropped);
        assert!(slot.is_none());
        assert_eq!(dropped, 0);
        assert!(matches!(rx.try_recv(), Ok(Msg::Frames(b)) if b.len() == 5));
    }

    #[test]
    fn flush_with_a_full_queue_drops_frames_and_keeps_the_block() {
        let (tx, _rx) = sync_channel(1);
        tx.send(Msg::Shutdown).unwrap();
        let mut slot = Some(block_with(5));
        let mut dropped = 0;
        flush(&mut slot, &tx, &mut dropped);
        assert_eq!(dropped, 5);
        let b = slot.expect("block kept for reuse");
        assert!(b.is_empty());
        assert_eq!((b.page, b.page_size), (3, 8));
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
        flush(&mut slot, &tx, &mut 0);
        assert!(slot.is_some());
        assert!(rx.try_recv().is_err());
    }
}
