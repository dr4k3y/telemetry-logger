use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tl_win::HiResTimer;
use tl_win::time::duration_to_qpc;

use crate::block::FrameBlock;
use crate::output::OutputConfig;
use crate::sampler::{Sampler, SamplerConfig, Shared};
use crate::session::TrackerConfig;
use crate::source::GameSource;
use crate::status::{Notify, SharedStatus, StatusSnapshot};
use crate::writer::{self, Msg};

/// Blocks in circulation (≈ 4 MiB). Three are being filled (one per page),
/// the rest give the writer several seconds of slack on a slow disk.
const POOL_SIZE: usize = 8;
const QUEUE_LEN: usize = 64;

#[derive(Debug, Clone)]
pub struct CaptureConfig {
    /// Polling period while recording and waiting for the next physics step.
    /// ACR publishes physics at 333 Hz but irregularly (median 3 ms, ~2 % of
    /// steps less than 1 ms apart), so a step can be missed if two arrive
    /// within one poll.
    pub poll_period: Duration,
    /// Sleep right after a new physics step was seen. The next step is rarely
    /// closer than this, so polling fast immediately afterwards only wastes
    /// wake-ups. Simulated on a 30 s trace of ACR: 1.5 ms then 0.25 ms halves
    /// the missed steps and cuts wake-ups by ~20 % compared to a fixed 0.5 ms.
    pub poll_after_frame: Duration,
    /// Polling period while the game runs but nothing is recorded.
    pub idle_poll_period: Duration,
    /// How often to look for the game while it is not running.
    pub attach_interval: Duration,
    /// Maximum age of a block before it is written (bounds data loss on a crash).
    pub flush_interval: Duration,
    /// Physics must have advanced within this window to count as driving.
    pub active_window: Duration,
    /// Stop after this long in the menu.
    pub menu_grace: Duration,
    /// Stop after this long paused or inactive.
    pub idle_timeout: Duration,
    /// zstd level for chunks (1 = fastest).
    pub zstd_level: i32,
    pub output: OutputConfig,
    pub app_version: String,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            poll_period: Duration::from_micros(250),
            poll_after_frame: Duration::from_micros(1500),
            idle_poll_period: Duration::from_millis(100),
            attach_interval: Duration::from_secs(2),
            flush_interval: Duration::from_secs(1),
            active_window: Duration::from_secs(1),
            menu_grace: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(120),
            zstd_level: 1,
            output: OutputConfig::default(),
            app_version: String::new(),
        }
    }
}

/// Running capture pipeline. Dropping it stops recording cleanly.
pub struct Capture {
    stop: Arc<AtomicBool>,
    auto_record: Arc<AtomicBool>,
    status: SharedStatus,
    tx: SyncSender<Msg>,
    sampler: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
}

impl Capture {
    /// Start the sampler and writer threads. `notify` is called (from a
    /// pipeline thread) whenever the status changes in a user-visible way.
    pub fn start<S: GameSource + 'static>(
        source: S,
        cfg: CaptureConfig,
        notify: Option<Notify>,
    ) -> io::Result<Self> {
        let (tx, rx) = sync_channel::<Msg>(QUEUE_LEN);
        let (pool_tx, pool_rx) = sync_channel::<FrameBlock>(POOL_SIZE);
        for _ in 0..POOL_SIZE {
            pool_tx.send(FrameBlock::new()).expect("pool has room");
        }

        let status = SharedStatus::new(notify);
        let stop = Arc::new(AtomicBool::new(false));
        let auto_record = Arc::new(AtomicBool::new(true));

        let writer = {
            let status = status.clone();
            let output = cfg.output.clone();
            let level = cfg.zstd_level;
            thread::Builder::new()
                .name("tl-writer".into())
                .spawn(move || writer::run(rx, pool_tx, status, output, level))?
        };

        let timer = HiResTimer::new()?;
        let sampler_cfg = SamplerConfig {
            poll_period: cfg.poll_period,
            poll_after_frame: cfg.poll_after_frame,
            idle_poll_period: cfg.idle_poll_period,
            attach_interval: cfg.attach_interval,
            flush_interval: cfg.flush_interval,
            tracker: TrackerConfig {
                active_window: duration_to_qpc(cfg.active_window),
                menu_grace: duration_to_qpc(cfg.menu_grace),
                idle_timeout: duration_to_qpc(cfg.idle_timeout),
            },
            app_version: cfg.app_version.clone(),
        };
        let shared = Shared {
            stop: stop.clone(),
            auto_record: auto_record.clone(),
            status: status.clone(),
        };
        let sampler_tx = tx.clone();
        let sampler = thread::Builder::new()
            .name("tl-sampler".into())
            .spawn(move || {
                Sampler::new(source, sampler_cfg, shared, sampler_tx, pool_rx, timer).run()
            })?;

        Ok(Self {
            stop,
            auto_record,
            status,
            tx,
            sampler: Some(sampler),
            writer: Some(writer),
        })
    }

    pub fn status(&self) -> StatusSnapshot {
        self.status.get()
    }

    /// Change the output settings; applies from the next recording on.
    pub fn set_output(&self, output: OutputConfig) {
        let _ = self.tx.send(Msg::SetOutput(Box::new(output)));
    }

    /// Enable or disable automatic recording. Disabling stops a recording in progress.
    pub fn set_auto_record(&self, on: bool) {
        self.auto_record.store(on, Ordering::Relaxed);
        self.status.update(|s| s.auto_record = on);
        if let Some(s) = &self.sampler {
            s.thread().unpark();
        }
    }

    /// Stop recording, finish the current file, join the threads and return
    /// the final status.
    pub fn shutdown(mut self) -> StatusSnapshot {
        self.stop_threads();
        self.status.get()
    }

    fn stop_threads(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.sampler.take() {
            s.thread().unpark();
            let _ = s.join();
        }
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop_threads();
    }
}
