use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tl_win::HiResTimer;
use tl_win::time::duration_to_qpc;

use crate::output::OutputConfig;
use crate::sampler::{Pool, Sampler, SamplerConfig, Shared};
use crate::session::TrackerConfig;
use crate::source::{GameSource, Polling};
use crate::status::{Notify, SharedStatus, StatusSnapshot};
use crate::writer::{self, Msg};

/// Blocks in circulation (≈ 4 MiB). Three are being filled (one per page),
/// the rest give the writer several seconds of slack on a slow disk. They
/// are made when the first recording begins and freed while the game is
/// detached.
const POOL_SIZE: usize = 8;
const QUEUE_LEN: usize = 64;

/// Called on a background thread after a recording was saved, with its final path, e.g. to post-process it.
pub type AfterFinish = fn(path: &Path, zstd_level: i32);

#[derive(Debug, Clone)]
pub struct CaptureConfig {
    /// Polling while driving; each game crate provides tuned defaults.
    pub polling: Polling,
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
    /// Record these pages (by name) at most this many times per second
    /// (frames in between are skipped). Stored in the recording's metadata.
    pub record_rates: Vec<(&'static str, u32)>,
    pub output: OutputConfig,
    pub app_version: String,
    /// Run on each saved recording, on its own background thread; the logger waits for it on shutdown.
    pub after_finish: Option<AfterFinish>,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            polling: Polling::default(),
            idle_poll_period: Duration::from_millis(100),
            attach_interval: Duration::from_secs(2),
            flush_interval: Duration::from_secs(1),
            active_window: Duration::from_secs(1),
            menu_grace: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(120),
            zstd_level: 1,
            record_rates: Vec::new(),
            output: OutputConfig::default(),
            app_version: String::new(),
            after_finish: None,
        }
    }
}

/// Running capture pipeline. Dropping it stops recording cleanly.
pub struct Capture {
    stop: Arc<AtomicBool>,
    auto_record: Arc<AtomicBool>,
    status: SharedStatus,
    tx: SyncSender<Msg>,
    /// Output settings that did not fit in the writer queue yet.
    pending_output: Mutex<Option<OutputConfig>>,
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
        let (pool, pool_tx) = Pool::new(POOL_SIZE);

        let status = SharedStatus::new(notify);
        let stop = Arc::new(AtomicBool::new(false));
        let auto_record = Arc::new(AtomicBool::new(true));

        let game = source.game_id();
        let writer = {
            let status = status.clone();
            let output = cfg.output.clone();
            let level = cfg.zstd_level;
            let after_finish = cfg.after_finish;
            thread::Builder::new()
                .name(format!("tl-writer-{game}"))
                .spawn(move || {
                    writer::run(rx, pool_tx, status, output, level, after_finish, game)
                })?
        };

        let timer = HiResTimer::new()?;
        let sampler_cfg = SamplerConfig {
            polling: cfg.polling,
            idle_poll_period: cfg.idle_poll_period,
            attach_interval: cfg.attach_interval,
            flush_interval: cfg.flush_interval,
            tracker: TrackerConfig {
                active_window: duration_to_qpc(cfg.active_window),
                menu_grace: duration_to_qpc(cfg.menu_grace),
                idle_timeout: duration_to_qpc(cfg.idle_timeout),
            },
            app_version: cfg.app_version.clone(),
            record_rates: cfg.record_rates.clone(),
        };
        let shared = Shared {
            stop: stop.clone(),
            auto_record: auto_record.clone(),
            status: status.clone(),
        };
        let sampler_tx = tx.clone();
        let sampler = thread::Builder::new()
            .name(format!("tl-sampler-{}", source.game_id()))
            .spawn(move || {
                Sampler::new(source, sampler_cfg, shared, sampler_tx, pool, timer).run()
            })?;

        Ok(Self {
            stop,
            auto_record,
            status,
            tx,
            pending_output: Mutex::new(None),
            sampler: Some(sampler),
            writer: Some(writer),
        })
    }

    /// The current status. Also sends output settings still waiting for
    /// room in the writer queue.
    pub fn status(&self) -> StatusSnapshot {
        self.send_pending_output(None);
        self.status.get()
    }

    /// Change the output settings; applies from the next recording on.
    /// Never waits for the writer: if its queue is full, the latest
    /// settings are kept and sent at the next `set_output` or `status`
    /// call.
    pub fn set_output(&self, output: OutputConfig) {
        self.send_pending_output(Some(output));
    }

    fn send_pending_output(&self, newer: Option<OutputConfig>) {
        let mut pending = self
            .pending_output
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if newer.is_some() {
            *pending = newer;
        }
        try_send_output(&self.tx, &mut pending);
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
            if s.join().is_err() {
                self.status
                    .update(|st| st.error = Some("sampler thread panicked".into()));
            }
        }
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(w) = self.writer.take()
            && w.join().is_err()
        {
            self.status
                .update(|st| st.error = Some("writer thread panicked".into()));
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop_threads();
    }
}

/// Send the settings in `pending` to the writer without waiting; keep them
/// when its queue is full.
fn try_send_output(tx: &SyncSender<Msg>, pending: &mut Option<OutputConfig>) {
    let Some(output) = pending.take() else {
        return;
    };
    if let Err(TrySendError::Full(Msg::SetOutput(output))) =
        tx.try_send(Msg::SetOutput(Box::new(output)))
    {
        *pending = Some(*output);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn output(dir: &str) -> Option<OutputConfig> {
        Some(OutputConfig {
            dir: PathBuf::from(dir),
            ..OutputConfig::default()
        })
    }

    fn sent_dir(msg: Msg) -> PathBuf {
        match msg {
            Msg::SetOutput(o) => o.dir,
            _ => panic!("not SetOutput"),
        }
    }

    #[test]
    fn output_on_a_full_queue_does_not_block_and_is_kept() {
        let (tx, rx) = sync_channel(1);
        tx.send(Msg::Shutdown).unwrap();
        let mut pending = output("a");
        try_send_output(&tx, &mut pending);
        assert_eq!(pending.as_ref().unwrap().dir, PathBuf::from("a"));

        // Newer settings replace the kept ones; they go once there is room.
        pending = output("b");
        assert!(matches!(rx.try_recv(), Ok(Msg::Shutdown)));
        try_send_output(&tx, &mut pending);
        assert!(pending.is_none());
        assert_eq!(sent_dir(rx.try_recv().unwrap()), PathBuf::from("b"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn output_to_a_gone_writer_is_dropped() {
        let (tx, rx) = sync_channel(1);
        drop(rx);
        let mut pending = output("a");
        try_send_output(&tx, &mut pending);
        assert!(pending.is_none());
    }
}
